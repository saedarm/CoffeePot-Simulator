//! Hardware side: ESP32-C6, TMC2209, MAX31865 + PT100, HX711, Shelly plug.
//! What happens when is decided in lib.rs.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use core::{
    cell::Cell,
    net::Ipv4Addr,
    sync::atomic::{AtomicBool, Ordering},
};

use critical_section::Mutex;
use embassy_executor::Spawner;
use embassy_net::{Runner, Stack, StackResources, tcp::TcpSocket};
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull},
    mcpwm::{
        McPwm, PeripheralClockConfig,
        operator::PwmPinConfig,
        timer::{PeriodUpdatingMethod, PwmWorkingMode},
    },
    ram,
    rng::Rng,
    rtc_cntl::{Rtc, RwdtStage},
    spi::{Mode, master::Spi},
    time::Rate,
    timer::timg::TimerGroup,
};
use esp_println::println;
use esp_radio::wifi::{
    AuthenticationMethodConfig, Config as WifiConfig, ControllerConfig, Interface, WifiController,
    sta::StationConfig,
};
use pourover::{
    Brew, Inputs, Led, Outputs, PLUG_CUTOFF_S, Plug, State, http_body, parse_plug, pt100_c,
};
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

// ---------------------------------------------------------------- settings

/// The Shelly's address on your network. `None` = start the kettle by hand and
/// press the button once it has clicked off. Start with `None`.
const PLUG_IP: Option<Ipv4Addr> = None;
// const PLUG_IP: Option<Ipv4Addr> = Some(Ipv4Addr::new(192, 168, 1, 50));

// Wi-Fi name and password come from the environment when you build.
const WIFI_SSID: Option<&str> = option_env!("WIFI_SSID");
const WIFI_PASSWORD: Option<&str> = option_env!("WIFI_PASSWORD");

/// Scale calibration. Both numbers come from the "raw" value in the log.
const SCALE_ZERO_RAW: i32 = 0;
const SCALE_COUNTS_PER_G: f32 = 400.0;

/// 200 steps/turn x 8 microsteps / 1 ml per turn. Adjust if the logged flow is off.
const STEPS_PER_ML: f32 = 1600.0;
/// Speed ramp, in ml/min per second.
const RAMP: f32 = 300.0;

/// MAX31865 reference resistor, and 3-wire (true) or 2/4-wire (false) probe.
const RTD_REF_OHMS: f32 = 430.0;
const RTD_3_WIRE: bool = true;

// ------------------------------------------------- shared with the Wi-Fi task

static WANT_HEAT: AtomicBool = AtomicBool::new(false);
static PLUG: Mutex<Cell<Option<(Instant, Plug)>>> = Mutex::new(Cell::new(None));

// -------------------------------------------------------------------- main

#[esp_hal::main]
async fn main(spawner: Spawner) -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    // Pump driver off before anything else. EN is active low.
    let mut pump_en = Output::new(p.GPIO20, Level::High, OutputConfig::default());
    let _pump_dir = Output::new(p.GPIO19, Level::Low, OutputConfig::default());

    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE);
    esp_alloc::heap_allocator!(size: 64 * 1024);
    esp_rtos::start(TimerGroup::new(p.TIMG0).timer0);

    if PLUG_IP.is_some() {
        start_wifi(&spawner, p.WIFI);
    }

    // Step pulses come from the motor-control PWM hardware, so Wi-Fi traffic
    // can't make them stutter. The timer counts at 5 MHz.
    let clock = PeripheralClockConfig::with_frequency(Rate::from_mhz(40)).unwrap();
    let mut pwm = McPwm::new(p.MCPWM0, clock);
    pwm.operator0.set_timer(&pwm.timer0);
    let mut step_pin = pwm
        .operator0
        .with_pin_a(p.GPIO18, PwmPinConfig::UP_ACTIVE_HIGH);
    step_pin.set_timestamp(25); // 5 µs high

    let mut rtd = Rtd {
        spi: Spi::new(
            p.SPI2,
            esp_hal::spi::master::Config::default()
                .with_frequency(Rate::from_mhz(1))
                .with_mode(Mode::_1),
        )
        .unwrap()
        .with_sck(p.GPIO6)
        .with_mosi(p.GPIO7)
        .with_miso(p.GPIO2),
        cs: Output::new(p.GPIO10, Level::High, OutputConfig::default()),
    };
    rtd.init();

    let mut scale = Scale {
        data: Input::new(p.GPIO22, InputConfig::default().with_pull(Pull::Up)),
        clock: Output::new(p.GPIO23, Level::Low, OutputConfig::default()),
        recent: [0; 3],
        count: 0,
        last: Instant::now(),
    };

    let button = Input::new(p.GPIO21, InputConfig::default().with_pull(Pull::Up));
    let mut led = Output::new(p.GPIO11, Level::Low, OutputConfig::default());

    // Resets the board if this loop ever hangs. The pump then stops, and the
    // plug is told to switch off as soon as Wi-Fi is back.
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, esp_hal::time::Duration::from_secs(2));
    rtc.rwdt.enable();

    let mut brew = Brew::new(PLUG_IP.is_none());
    let mut shown = brew.state();
    let mut flow = 0.0f32;
    let mut water = (Instant::now(), None);
    let mut button_ticks = 0u8;
    let mut pour_start: Option<(Instant, f32)> = None;
    let mut previous = Instant::now();
    let mut ticker = Ticker::every(Duration::from_millis(20));

    // Button held during power-up = pump test, until the next power cycle.
    let pump_test = button.is_low();
    if pump_test {
        println!("PUMP TEST: hold the button to run the pump");
    }
    println!(
        "ready ({})",
        if PLUG_IP.is_some() {
            "smart plug"
        } else {
            "manual kettle"
        }
    );

    for tick in 0u32.. {
        ticker.next().await;
        rtc.rwdt.feed();
        let now = Instant::now();
        let dt = (now - previous).as_micros() as f32 / 1e6;
        previous = now;

        scale.poll(now);
        let scale_g = scale.grams(now);
        if tick % 10 == 0 {
            // Ride out a single bad reading, but not a whole second of them.
            let reading = rtd.read_c();
            if reading.is_some() || now - water.0 > Duration::from_secs(1) {
                water = (now, reading);
            }
        }
        let water_c = water.1;

        // Pressed = held for 60 ms. Counts once per press.
        button_ticks = if button.is_low() {
            button_ticks.saturating_add(1)
        } else {
            0
        };

        let plug = critical_section::with(|cs| PLUG.borrow(cs).get())
            .filter(|(at, _)| now - *at < Duration::from_secs(5))
            .map(|(_, plug)| plug);

        let out = if pump_test {
            // Heater stays off; the pump runs only while the button is down.
            let pump_ml_min = if button.is_low() {
                pourover::POUR_ML_MIN
            } else {
                0.0
            };
            Outputs {
                heat: false,
                pump_ml_min,
                led: Led::On,
            }
        } else {
            brew.step(
                dt,
                &Inputs {
                    pressed: button_ticks == 3,
                    water_c,
                    scale_g,
                    plug,
                },
            )
        };
        WANT_HEAT.store(out.heat, Ordering::Relaxed);

        // Pump: ramp up, ramp down on a normal stop, cut dead on a fault.
        let fault = matches!(brew.state(), State::Fault(_));
        let change = RAMP * dt;
        flow = if fault {
            0.0
        } else {
            flow + (out.pump_ml_min - flow).clamp(-change, change)
        };
        let steps_per_s = flow / 60.0 * STEPS_PER_ML;
        if steps_per_s >= 80.0 {
            let period = (5_000_000.0 / steps_per_s) as u16 - 1;
            pwm.timer0.start(
                clock
                    .timer_clock_with_prescaler(period, PwmWorkingMode::Increase, 7)
                    .with_period_updating_method(PeriodUpdatingMethod::TimerEqualsZero),
            );
            pump_en.set_low();
        } else {
            pump_en.set_high();
            pwm.timer0.stop();
        }

        led.set_level(match out.led {
            Led::Off => Level::Low,
            Led::On => Level::High,
            Led::SlowBlink => Level::from(tick % 50 < 25),
            Led::FastBlink => Level::from(tick % 10 < 5),
        });

        if brew.state() != shown {
            let poured = brew.poured_g(scale_g.unwrap_or(0.0));
            if let Some((at, from)) = pour_start.take() {
                let minutes = (now - at).as_millis() as f32 / 60_000.0;
                println!(
                    "measured flow {:.0} ml/min (asked for {:.0})",
                    (poured - from) / minutes,
                    pourover::POUR_ML_MIN
                );
            }
            if brew.state() == State::Pour {
                pour_start = Some((now, poured));
            }
            shown = brew.state();
            println!("--> {shown:?}");
        }
        if tick % 50 == 0 {
            println!(
                "{shown:?}  water {water_c:?} C  scale {scale_g:?} g (raw {})  plug {plug:?}",
                scale.raw()
            );
        }
    }
    unreachable!()
}

// ----------------------------------------------------------------- sensors

/// HX711 load cell amplifier.
struct Scale {
    data: Input<'static>,
    clock: Output<'static>,
    recent: [i32; 3],
    count: usize,
    last: Instant,
}

impl Scale {
    /// Takes a reading if one is ready. The chip pulls the data line low.
    fn poll(&mut self, now: Instant) {
        if self.data.is_high() {
            return;
        }
        let delay = Delay::new();
        // Holding the clock high for 60 µs powers the chip down, so don't let
        // an interrupt stretch a pulse.
        let bits = critical_section::with(|_| {
            let mut bits = 0u32;
            for n in 0..25 {
                self.clock.set_high();
                delay.delay_micros(1);
                // The 25th pulse picks channel A, gain 128 for the next reading.
                if n < 24 {
                    bits = bits << 1 | self.data.is_high() as u32;
                }
                self.clock.set_low();
                delay.delay_micros(1);
            }
            bits
        });
        let value = (bits << 8) as i32 >> 8;
        // A disconnected load cell pins the reading at one end; a disconnected
        // chip reads as 0 or -1. Skip them, and the reading goes stale.
        if !matches!(value, 0x7F_FFFF | -0x80_0000 | 0 | -1) {
            self.recent[self.count % 3] = value;
            self.count += 1;
            self.last = now;
        }
    }

    /// Middle of the last three readings, so one bad sample is ignored.
    fn raw(&self) -> i32 {
        let mut r = self.recent;
        r.sort_unstable();
        r[1]
    }

    fn grams(&self, now: Instant) -> Option<f32> {
        (self.count >= 3 && now - self.last < Duration::from_secs(1))
            .then(|| (self.raw() - SCALE_ZERO_RAW) as f32 / SCALE_COUNTS_PER_G)
    }
}

/// PT100 probe on a MAX31865.
struct Rtd {
    spi: Spi<'static, esp_hal::Blocking>,
    cs: Output<'static>,
}

impl Rtd {
    fn init(&mut self) {
        // Bias on, continuous conversion, clear faults, 60 Hz filter.
        let config = 0b1100_0010 | (RTD_3_WIRE as u8) << 4;
        self.transfer(&mut [0x80, config]);
    }

    fn read_c(&mut self) -> Option<f32> {
        let mut buf = [0x01, 0, 0];
        self.transfer(&mut buf);
        let word = u16::from_be_bytes([buf[1], buf[2]]);
        let c = pt100_c((word >> 1) as f32 * RTD_REF_OHMS / 32768.0);
        // Lowest bit is the chip's fault flag. The range check catches an open
        // or shorted probe and a disconnected board.
        if word & 1 == 1 || !(1.0..=115.0).contains(&c) {
            self.init();
            return None;
        }
        Some(c)
    }

    fn transfer(&mut self, buf: &mut [u8]) {
        self.cs.set_low();
        if self.spi.transfer(buf).is_err() {
            buf.fill(0xFF); // reads back as a fault
        }
        self.cs.set_high();
    }
}

// --------------------------------------------------------- Wi-Fi and the plug

fn start_wifi(spawner: &Spawner, wifi: esp_hal::peripherals::WIFI<'static>) {
    let ssid = WIFI_SSID.expect("set WIFI_SSID when building");
    let password = WIFI_PASSWORD.expect("set WIFI_PASSWORD when building");
    let station = StationConfig::default()
        .with_ssid(ssid.try_into().unwrap())
        .with_authentication(AuthenticationMethodConfig::Wpa2Personal(
            password.try_into().unwrap(),
        ));
    let interface = Interface::station();
    let controller = WifiController::new(
        wifi,
        ControllerConfig::default().with_initial_config(WifiConfig::Station(station)),
    )
    .unwrap();

    static RESOURCES: StaticCell<StackResources<3>> = StaticCell::new();
    let rng = Rng::new();
    let (stack, runner) = embassy_net::new(
        interface,
        embassy_net::Config::dhcpv4(Default::default()),
        RESOURCES.init(StackResources::new()),
        (rng.random() as u64) << 32 | rng.random() as u64,
    );
    spawner.spawn(wifi_task(controller).unwrap());
    spawner.spawn(net_task(runner).unwrap());
    spawner.spawn(plug_task(stack).unwrap());
}

#[embassy_executor::task]
async fn wifi_task(mut controller: WifiController<'static>) {
    loop {
        match controller.connect_async().await {
            Ok(_) => {
                println!("wifi connected");
                let _ = controller.wait_for_disconnect_async().await;
                println!("wifi lost");
            }
            Err(e) => println!("wifi failed: {e:?}"),
        }
        Timer::after_secs(3).await;
    }
}

#[embassy_executor::task]
async fn net_task(mut runner: Runner<'static, Interface>) {
    runner.run().await
}

/// Once a second: make the plug match WANT_HEAT, then read its state back.
#[embassy_executor::task]
async fn plug_task(stack: Stack<'static>) {
    let mut switched_on = false;
    let mut known_off = false;
    loop {
        stack.wait_config_up().await;
        let want = WANT_HEAT.load(Ordering::Relaxed);
        if want && !switched_on {
            // Sent once per brew, so the plug's own cutoff is never extended.
            let path = format!("Switch.Set?id=0&on=true&toggle_after={PLUG_CUTOFF_S}");
            known_off = false;
            switched_on = get(stack, &path, |_| ()).await.is_some();
        } else if !want {
            switched_on = false;
            if !known_off {
                get(stack, "Switch.Set?id=0&on=false", |_| ()).await;
            }
        }
        if let Some(Some(plug)) = get(stack, "Switch.GetStatus?id=0", parse_plug).await {
            known_off = !plug.on;
            critical_section::with(|cs| PLUG.borrow(cs).set(Some((Instant::now(), plug))));
        }
        Timer::after_secs(1).await;
    }
}

/// GET /rpc/`path` from the plug and hand the body to `read`.
async fn get<T>(stack: Stack<'static>, path: &str, read: impl FnOnce(&str) -> T) -> Option<T> {
    let ip = PLUG_IP?;
    let (mut rx, mut tx, mut buf) = ([0u8; 1536], [0u8; 256], [0u8; 1536]);
    let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
    let exchange = async {
        socket.connect((ip, 80)).await.ok()?;
        for part in [
            "GET /rpc/",
            path,
            " HTTP/1.1\r\nHost: plug\r\nConnection: close\r\n\r\n",
        ] {
            let mut bytes = part.as_bytes();
            while !bytes.is_empty() {
                let n = socket.write(bytes).await.ok()?;
                bytes = &bytes[n..];
            }
        }
        let mut len = 0;
        loop {
            let n = socket.read(&mut buf[len..]).await.ok()?;
            len += n;
            if let Some(body) = core::str::from_utf8(&buf[..len]).ok().and_then(http_body) {
                return Some(read(body));
            }
            if n == 0 {
                return None;
            }
        }
    };
    with_timeout(Duration::from_secs(3), exchange).await.ok()?
}
