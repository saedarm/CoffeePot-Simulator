//! Brew logic. No hardware code and no dependencies, so it can be tested on a
//! PC with `cargo test-pc`. `main.rs` reads the sensors, calls `Brew::step`
//! fifty times a second, and does what the returned `Outputs` say.
#![cfg_attr(not(test), no_std)]

// ---------------------------------------------------------------- settings

/// Water to pour, in grams (1 g = 1 ml). 82 g of coffee goes with this.
pub const TARGET_G: f32 = 1500.0;
pub const BLOOM_G: f32 = 200.0;
pub const BLOOM_WAIT_S: f32 = 45.0;

pub const PRIME_ML_MIN: f32 = 150.0;
pub const POUR_ML_MIN: f32 = 300.0;

/// The plug is switched off here, just before the boil.
pub const HEAT_TO_C: f32 = 95.0;
/// The pump only runs on water in this range. Hotter risks vapor in the suction tube.
pub const PUMP_MIN_C: f32 = 90.0;
pub const PUMP_MAX_C: f32 = 97.0;

/// Weight of the empty carafe + cone + filter + dry coffee. Measure yours.
pub const SETUP_G: f32 = 700.0;
/// How far off SETUP_G may be at the start. Catches a missing or full carafe.
pub const SETUP_TOLERANCE_G: f32 = 75.0;

/// The plug switches itself off after this long, even if this board has died.
pub const PLUG_CUTOFF_S: u32 = 600;

const DRIP_S: f32 = 75.0;
const SETTLE_TIMEOUT_S: f32 = 900.0;
const PRIME_TIMEOUT_S: f32 = 60.0;
const STALL_S: f32 = 10.0;

// ------------------------------------------------------------------- types

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plug {
    pub on: bool,
    pub watts: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Inputs {
    /// True for one step when the button is pressed.
    pub pressed: bool,
    /// `None` means the sensor failed or its reading is stale.
    pub water_c: Option<f32>,
    pub scale_g: Option<f32>,
    pub plug: Option<Plug>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Led {
    Off,
    /// Brewing.
    On,
    /// Waiting for a person: press the kettle lever.
    SlowBlink,
    /// Fault. Press the button to clear it.
    FastBlink,
}

#[derive(Clone, Copy, Debug)]
pub struct Outputs {
    pub heat: bool,
    pub pump_ml_min: f32,
    pub led: Led,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Idle,
    Heat,
    Settle,
    Prime,
    Bloom,
    BloomWait,
    Pour,
    Drip,
    Done,
    Fault(Fault),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    StoppedByUser,
    TempSensor,
    Scale,
    /// Carafe missing, not empty, or the scale is not calibrated yet.
    CheckCarafe,
    PlugOffline,
    /// The kettle drew power and then stopped before the water was hot.
    KettleStoppedEarly,
    KettleTimeout,
    WaterTooCold,
    WaterTooHot,
    /// The kettle had power while the pump was running.
    HeaterOnWhilePumping,
    NoFlow,
    /// Pumped far more than the scale saw.
    Overrun,
}

// ----------------------------------------------------------- state machine

pub struct Brew {
    state: State,
    /// No smart plug: a person runs the kettle and presses start once it clicks off.
    manual_kettle: bool,
    in_state_s: f32,
    /// Whether the kettle has been seen drawing power this brew.
    kettle_seen: bool,
    plug_lost_s: f32,
    tare_g: f32,
    pumped_ml: f32,
    progress_g: f32,
    stall_s: f32,
}

impl Brew {
    pub const fn new(manual_kettle: bool) -> Self {
        Self {
            state: State::Idle,
            manual_kettle,
            in_state_s: 0.0,
            kettle_seen: false,
            plug_lost_s: 0.0,
            tare_g: 0.0,
            pumped_ml: 0.0,
            progress_g: 0.0,
            stall_s: 0.0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn poured_g(&self, scale_g: f32) -> f32 {
        scale_g - self.tare_g
    }

    /// Advance by `dt` seconds.
    pub fn step(&mut self, dt: f32, i: &Inputs) -> Outputs {
        self.in_state_s += dt;
        let next = self.next_state(dt, i).unwrap_or_else(State::Fault);
        if next != self.state {
            self.state = next;
            self.in_state_s = 0.0;
            self.stall_s = 0.0;
        }

        let pump_ml_min = match self.state {
            State::Prime => PRIME_ML_MIN,
            State::Bloom | State::Pour => POUR_ML_MIN,
            _ => 0.0,
        };
        self.pumped_ml += pump_ml_min / 60.0 * dt;

        Outputs {
            heat: self.state == State::Heat,
            pump_ml_min,
            led: match self.state {
                State::Idle | State::Done => Led::Off,
                State::Fault(_) => Led::FastBlink,
                State::Heat if !self.kettle_seen && self.in_state_s > 5.0 => Led::SlowBlink,
                _ => Led::On,
            },
        }
    }

    fn next_state(&mut self, dt: f32, i: &Inputs) -> Result<State, Fault> {
        if i.pressed {
            return match self.state {
                State::Idle => self.start(i),
                State::Done | State::Fault(_) => Ok(State::Idle),
                _ => Err(Fault::StoppedByUser),
            };
        }

        match self.state {
            State::Idle | State::Done | State::Fault(_) => Ok(self.state),

            State::Heat => {
                let water = i.water_c.ok_or(Fault::TempSensor)?;
                if water >= HEAT_TO_C {
                    return Ok(State::Settle);
                }
                if self.in_state_s > PLUG_CUTOFF_S as f32 {
                    return Err(Fault::KettleTimeout);
                }
                match i.plug {
                    Some(p) => {
                        self.plug_lost_s = 0.0;
                        if p.on && p.watts > 500.0 {
                            self.kettle_seen = true;
                        } else if self.kettle_seen && p.watts < 50.0 {
                            return Err(Fault::KettleStoppedEarly);
                        }
                    }
                    None => {
                        self.plug_lost_s += dt;
                        if self.plug_lost_s > 15.0 {
                            return Err(Fault::PlugOffline);
                        }
                    }
                }
                Ok(State::Heat)
            }

            State::Settle => {
                let water = i.water_c.ok_or(Fault::TempSensor)?;
                let heater_off =
                    self.manual_kettle || i.plug.is_some_and(|p| !p.on && p.watts < 5.0);
                if water < PUMP_MIN_C {
                    Err(Fault::WaterTooCold)
                } else if water <= PUMP_MAX_C && heater_off {
                    self.tare_g = check_setup(i.scale_g)?;
                    self.pumped_ml = 0.0;
                    self.progress_g = 0.0;
                    Ok(State::Prime)
                } else if self.in_state_s > SETTLE_TIMEOUT_S {
                    Err(if heater_off {
                        Fault::WaterTooHot
                    } else {
                        Fault::PlugOffline
                    })
                } else {
                    Ok(State::Settle)
                }
            }

            State::Prime => {
                let poured = self.check_pumping(i)?;
                if poured >= 5.0 {
                    self.progress_g = poured;
                    Ok(State::Bloom)
                } else if self.in_state_s > PRIME_TIMEOUT_S {
                    Err(Fault::NoFlow)
                } else {
                    Ok(State::Prime)
                }
            }

            State::Bloom | State::Pour => {
                let poured = self.check_pumping(i)?;
                if poured >= self.progress_g + 3.0 {
                    self.progress_g = poured;
                    self.stall_s = 0.0;
                } else {
                    self.stall_s += dt;
                }
                if self.state == State::Bloom && poured >= BLOOM_G {
                    Ok(State::BloomWait)
                } else if poured >= TARGET_G {
                    Ok(State::Drip)
                } else if self.stall_s > STALL_S {
                    Err(Fault::NoFlow)
                } else if self.pumped_ml > poured * 1.4 + 100.0 {
                    Err(Fault::Overrun)
                } else {
                    Ok(self.state)
                }
            }

            State::BloomWait if self.in_state_s >= BLOOM_WAIT_S => Ok(State::Pour),
            State::BloomWait => Ok(State::BloomWait),

            // Timed, because the cone sits on the carafe: water draining from
            // one to the other does not change the weight.
            State::Drip if self.in_state_s >= DRIP_S => Ok(State::Done),
            State::Drip => Ok(State::Drip),
        }
    }

    fn start(&mut self, i: &Inputs) -> Result<State, Fault> {
        check_setup(i.scale_g)?;
        i.water_c.ok_or(Fault::TempSensor)?;
        self.kettle_seen = false;
        self.plug_lost_s = 0.0;
        if self.manual_kettle {
            return Ok(State::Settle);
        }
        i.plug.ok_or(Fault::PlugOffline)?;
        Ok(State::Heat)
    }

    /// Checks that apply whenever the pump runs. Returns grams poured so far.
    fn check_pumping(&self, i: &Inputs) -> Result<f32, Fault> {
        // The plug was confirmed off before pumping began, so a short Wi-Fi
        // dropout is tolerated. Any report of power is not.
        if i.plug.is_some_and(|p| p.on || p.watts >= 5.0) {
            return Err(Fault::HeaterOnWhilePumping);
        }
        let poured = self.poured_g(i.scale_g.ok_or(Fault::Scale)?);
        if poured < -30.0 {
            return Err(Fault::CheckCarafe);
        }
        Ok(poured)
    }
}

fn check_setup(scale_g: Option<f32>) -> Result<f32, Fault> {
    let g = scale_g.ok_or(Fault::Scale)?;
    if (g - SETUP_G).abs() > SETUP_TOLERANCE_G {
        return Err(Fault::CheckCarafe);
    }
    Ok(g)
}

// ----------------------------------------------------------------- parsing

/// PT100 resistance to °C, for 0 °C and up.
pub fn pt100_c(ohms: f32) -> f32 {
    // R = 100 (1 + A t + B t²), solved by repeated substitution.
    const A: f32 = 3.9083e-3;
    const B: f32 = -5.775e-7;
    let x = ohms / 100.0 - 1.0;
    let mut t = x / A;
    for _ in 0..5 {
        t = x / (A + B * t);
    }
    t
}

/// Body of a complete `200` HTTP response, or `None` if it isn't one (yet).
pub fn http_body(response: &str) -> Option<&str> {
    let (head, body) = response.split_once("\r\n\r\n")?;
    let mut lines = head.lines();
    if lines.next()?.split(' ').nth(1)? != "200" {
        return None;
    }
    let len: usize = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))?
        .1
        .trim()
        .parse()
        .ok()?;
    body.get(..len)
}

/// Reads the two fields we need from Shelly's Switch.GetStatus reply.
pub fn parse_plug(json: &str) -> Option<Plug> {
    Some(Plug {
        on: field(json, "\"output\":")?.parse().ok()?,
        watts: field(json, "\"apower\":")?.parse().ok()?,
    })
}

fn field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let rest = &json[json.find(key)? + key.len()..];
    Some(rest[..rest.find([',', '}'])?].trim())
}

// ------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.02;

    /// A crude kettle, plug, pump and scale.
    struct Rig {
        brew: Brew,
        water_c: f32,
        kettle_ml: f32,
        carafe_g: f32,
        tube_ml: f32,
        lever: bool,
        plug_online: bool,
        stuck_on: bool,
        pump_works: bool,
        carafe_there: bool,
        last: Outputs,
        max_pump_while_hot: f32,
    }

    impl Rig {
        fn new(manual: bool) -> Self {
            Rig {
                brew: Brew::new(manual),
                water_c: 20.0,
                kettle_ml: 1700.0,
                carafe_g: 0.0,
                tube_ml: 0.0,
                lever: true,
                plug_online: !manual,
                stuck_on: false,
                pump_works: true,
                carafe_there: true,
                last: Outputs {
                    heat: false,
                    pump_ml_min: 0.0,
                    led: Led::Off,
                },
                max_pump_while_hot: 0.0,
            }
        }

        fn tick(&mut self, pressed: bool) {
            let on = self.last.heat || self.stuck_on;
            let watts = if on && self.lever { 1500.0 } else { 0.0 };
            self.water_c += (watts * 0.9 - 60.0) * DT / (4.186 * self.kettle_ml.max(50.0));
            if self.pump_works {
                let ml = (self.last.pump_ml_min / 60.0 * DT).min(self.kettle_ml);
                self.kettle_ml -= ml;
                self.tube_ml += ml;
                let out = (self.tube_ml - 20.0).max(0.0);
                self.tube_ml -= out;
                self.carafe_g += out;
            }
            if watts > 0.0 {
                self.max_pump_while_hot = self.max_pump_while_hot.max(self.last.pump_ml_min);
            }
            let scale = if self.carafe_there {
                SETUP_G + self.carafe_g
            } else {
                0.0
            };
            self.last = self.brew.step(
                DT,
                &Inputs {
                    pressed,
                    water_c: Some(self.water_c),
                    scale_g: Some(scale),
                    plug: self.plug_online.then_some(Plug { on, watts }),
                },
            );
        }

        fn run_until(&mut self, limit_s: f32, done: impl Fn(State) -> bool) -> f32 {
            let mut t = 0.0;
            while t < limit_s && !done(self.brew.state()) {
                self.tick(false);
                t += DT;
            }
            t
        }

        fn finish(&mut self) -> State {
            self.run_until(3600.0, |s| matches!(s, State::Done | State::Fault(_)));
            self.tick(false);
            assert_eq!(self.last.pump_ml_min, 0.0);
            assert!(!self.last.heat);
            self.brew.state()
        }
    }

    #[test]
    fn full_brew() {
        let mut r = Rig::new(false);
        r.tick(true);
        let heat = r.run_until(3600.0, |s| s == State::Prime);
        let rest = r.run_until(3600.0, |s| s == State::Done);
        println!(
            "heat {heat:.0} s, pour and drip {rest:.0} s, poured {:.1} g, kettle left {:.0} ml",
            r.carafe_g, r.kettle_ml
        );
        assert_eq!(r.brew.state(), State::Done);
        assert!((r.carafe_g - TARGET_G).abs() < 5.0);
        assert!(r.kettle_ml > 100.0);
        assert_eq!(r.max_pump_while_hot, 0.0);
    }

    #[test]
    fn manual_kettle_brews_hot_and_refuses_cold() {
        let mut r = Rig::new(true);
        r.water_c = 99.0;
        r.tick(true);
        assert_eq!(r.finish(), State::Done);
        let mut r = Rig::new(true);
        r.tick(true);
        assert_eq!(r.finish(), State::Fault(Fault::WaterTooCold));
    }

    #[test]
    fn lever_not_pressed_blinks_then_times_out() {
        let mut r = Rig::new(false);
        r.lever = false;
        r.tick(true);
        r.run_until(10.0, |_| false);
        assert_eq!(r.last.led, Led::SlowBlink);
        assert_eq!(r.finish(), State::Fault(Fault::KettleTimeout));
    }

    #[test]
    fn lever_pops_early() {
        let mut r = Rig::new(false);
        r.tick(true);
        r.run_until(60.0, |_| false);
        r.lever = false;
        assert_eq!(r.finish(), State::Fault(Fault::KettleStoppedEarly));
    }

    #[test]
    fn plug_stuck_on_never_pumps() {
        let mut r = Rig::new(false);
        r.stuck_on = true;
        r.tick(true);
        assert!(matches!(r.finish(), State::Fault(_)));
        assert_eq!(r.max_pump_while_hot, 0.0);
    }

    #[test]
    fn heater_coming_on_stops_the_pump() {
        let mut r = Rig::new(false);
        r.tick(true);
        r.run_until(3600.0, |s| s == State::Pour);
        r.stuck_on = true;
        r.tick(false);
        assert_eq!(r.brew.state(), State::Fault(Fault::HeaterOnWhilePumping));
        assert_eq!(r.last.pump_ml_min, 0.0);
    }

    #[test]
    fn wifi_loss_while_heating_faults_but_while_pouring_does_not() {
        let mut r = Rig::new(false);
        r.tick(true);
        r.run_until(60.0, |_| false);
        r.plug_online = false;
        assert_eq!(r.finish(), State::Fault(Fault::PlugOffline));

        let mut r = Rig::new(false);
        r.tick(true);
        r.run_until(3600.0, |s| s == State::Pour);
        r.plug_online = false;
        assert_eq!(r.finish(), State::Done);
    }

    #[test]
    fn empty_kettle_dead_pump_and_missing_carafe() {
        let mut r = Rig::new(false);
        r.tick(true);
        r.run_until(3600.0, |s| s == State::Pour);
        r.kettle_ml = 100.0;
        assert_eq!(r.finish(), State::Fault(Fault::NoFlow));

        let mut r = Rig::new(false);
        r.pump_works = false;
        r.tick(true);
        assert_eq!(r.finish(), State::Fault(Fault::NoFlow));

        let mut r = Rig::new(false);
        r.tick(true);
        r.run_until(3600.0, |s| s == State::Pour);
        r.carafe_there = false;
        r.tick(false);
        assert_eq!(r.brew.state(), State::Fault(Fault::CheckCarafe));
    }

    #[test]
    fn wont_start_on_a_full_carafe() {
        let mut r = Rig::new(false);
        r.carafe_g = 400.0;
        r.tick(true);
        assert_eq!(r.brew.state(), State::Fault(Fault::CheckCarafe));
    }

    #[test]
    fn button_stops_then_clears() {
        let mut r = Rig::new(false);
        r.tick(true);
        r.run_until(3600.0, |s| s == State::Pour);
        r.tick(true);
        assert_eq!(r.brew.state(), State::Fault(Fault::StoppedByUser));
        assert_eq!(r.last.pump_ml_min, 0.0);
        r.tick(true);
        assert_eq!(r.brew.state(), State::Idle);
    }

    #[test]
    fn sensor_failures() {
        let mut b = Brew::new(false);
        let ok = Inputs {
            pressed: true,
            water_c: Some(20.0),
            scale_g: Some(SETUP_G),
            plug: Some(Plug {
                on: false,
                watts: 0.0,
            }),
        };
        b.step(DT, &ok);
        b.step(
            DT,
            &Inputs {
                pressed: false,
                water_c: None,
                ..ok
            },
        );
        assert_eq!(b.state(), State::Fault(Fault::TempSensor));
    }

    #[test]
    fn pt100_table_values() {
        for (ohms, c) in [(100.0, 0.0), (119.40, 50.0), (138.51, 100.0)] {
            assert!(
                (pt100_c(ohms) - c).abs() < 0.05,
                "{ohms} -> {}",
                pt100_c(ohms)
            );
        }
    }

    #[test]
    fn reads_shelly_reply() {
        let body =
            r#"{"id":0, "source":"HTTP_in", "output":true, "apower":1487.3, "voltage":120.1}"#;
        let full = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(
            parse_plug(http_body(&full).unwrap()),
            Some(Plug {
                on: true,
                watts: 1487.3
            })
        );
        assert_eq!(http_body(&full[..full.len() - 5]), None);
        assert_eq!(
            http_body("HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"),
            None
        );
    }
}
