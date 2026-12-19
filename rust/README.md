# pourover (Rust version)

Firmware for an automatic pour-over: an ESP32-C6 heats a kettle through a Shelly
smart plug, then pumps the water over the grounds by weight. Written in Rust.

- `src/lib.rs`: the brew steps, recipe and fault checks. No hardware code, tested on a PC.
- `src/main.rs`: pins, sensors, pump, Wi-Fi and calibration numbers.

**Status:** it compiles for the ESP32-C6 and the brew logic passes its tests, including
simulated full brews. It has not run on real hardware yet.

## Buy the ESP32-C6, not just any ESP32

Get an **ESP32-C6-DevKitC-1**. The C6 works with the normal Rust compiler; the original
ESP32 and the S3 need a special one. The code also uses a motor-pulse peripheral that the
C3 lacks.

## Wiring

| ESP32-C6 pin | Goes to |
|---|---|
| GPIO18 | TMC2209 STEP |
| GPIO19 | TMC2209 DIR |
| GPIO20 | TMC2209 EN, **plus a 10k resistor from EN to 3.3 V** |
| GPIO6 / 7 / 2 / 10 | MAX31865 CLK / SDI / SDO / CS |
| GPIO22 / 23 | HX711 DT / SCK |
| GPIO21 | Button to ground |
| GPIO11 | LED through a 330 ohm resistor to ground |
| 3.3 V | TMC2209 logic supply, MAX31865, HX711 |
| 5V | 24 V to 5 V converter output |
| GND | Everything, including the 24 V supply's negative |

- The EN resistor keeps the pump off while the board is starting or resetting.
- 24 V goes only to the TMC2209 motor input and the 5 V converter. Put a 100 uF, 50 V
  capacitor across the TMC2209's 24 V input.
- Set the converter to 5 V with a meter **before** connecting the board.
- Don't power the 5V pin from the converter and plug in USB at the same time unless your
  board's documentation says that is safe. For bench work, unplug the converter's 5 V
  output and use USB.
- Set the TMC2209 current limit below 1 A before connecting the pump. Leave it at 1/8
  microstepping.
- Never unplug the pump motor while the 24 V is on.
- Set the MAX31865 jumpers to match your probe (2, 3 or 4 wires), and `RTD_3_WIRE` in
  `main.rs`.

The load cell goes under the carafe, with the cone and filter sitting on the carafe. The
water tube must not touch either one, or the weight will be wrong.

## Install and flash

1. Install Rust from https://rustup.rs. The right version downloads by itself on first build.
2. `cargo install espflash --locked`
3. Plug in the board by USB, and in this folder run `cargo run --release`.

That builds, flashes and shows the log. `cargo test-pc` runs the logic tests.

## First runs, in this order

Leave `PLUG_IP` as `None` until step 5.

1. **Sensors.** Read the log. Room-temperature water should read about right, and the raw
   scale number should change when you press on the platform.
2. **Scale.** With the platform empty, copy the raw number into `SCALE_ZERO_RAW`. Put on
   something of known weight; `(raw - zero) / grams` is `SCALE_COUNTS_PER_G`. Then put the
   empty carafe, cone, filter and dry coffee on it, and copy the grams into `SETUP_G` in
   `lib.rs`. The machine refuses to start until this is right.
3. **Pump, cold water.** Hold the button while the board powers up. The pump now runs only
   while the button is held. If it runs backwards, swap the two wires of one motor coil
   (24 V off). Compare the scale's change per minute with 300 ml/min and correct
   `STEPS_PER_ML`. Power-cycle to leave this mode.
4. **Hot water, no coffee.** Fill the kettle, start it by hand, and press the button **only
   after it has clicked off**. Without the plug, the machine can't check that the kettle is
   off. Watch for leaks, a softening tube, or a pump that stops moving water.
5. **Smart plug.** In the Shelly app, set the power-on state to **off**, leave local password
   protection off, and give it a fixed address in your router. Put that address in `PLUG_IP`.
   Then build with your Wi-Fi details:

       $env:WIFI_SSID="name"; $env:WIFI_PASSWORD="password"; cargo run --release

   (PowerShell. On Mac or Linux: `WIFI_SSID=name WIFI_PASSWORD=password cargo run --release`.)
   The password is stored in the firmware on the board, not in the source.
6. **Safety checks.** Stay with it for all of these. With water in the kettle:
   - Press the button while heating. The plug should click off.
   - Start heating, then cut power to the board. The plug should switch itself off within
     10 minutes.
   - Unplug the Shelly and plug it back in. It should stay off.

## Using it

Fill the kettle to 1.7 L, set up the carafe and coffee, make sure the kettle lever is down,
and press the button. Press again at any time to stop.

| LED | Meaning |
|---|---|
| Off | Ready, or finished |
| On | Brewing |
| Slow blink | Press the kettle's lever |
| Fast blink | Fault. The log says which. Press the button to clear it |

After a finished brew, press once to reset and again to start the next one.

The plug turns off at 95 C, before the boil, so the kettle's lever normally stays down and
doesn't need pressing each time. **That also means the button can heat an empty kettle.**
Check the water first, every time.

## What it can't catch

- An empty kettle at the start. The kettle's own boil-dry protection covers that.
- A leaking tube between the pump and the basket, until the scale sees too little water.
  That takes up to 10 seconds with no flow, or longer with a partial leak.
- A cone that overflows onto the platform. Start at 300 ml/min and watch the first few brews.
