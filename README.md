# CoffeePot Simulator

My dad and I want to build an automatic coffee machine together. This repo is where we're
working out which one.

![The simulator brewing with a Bunn-style tank and our pump](docs/screenshot.png)

## How we got here

The first idea was simple: an electric kettle heats the water, then a small controller runs a
pump that pours it over the grounds, about 10 cups at a time. Then the questions piled up.
Which controller? Which pump? Can the pump even handle near-boiling water? What about just
using a Bunn, which already keeps a tank of hot water ready?

I had Claude, Anthropic's AI assistant, work through it with me:

- **Research.** It compared controllers, pump drivers, kettles, smart plugs, filter baskets
  and carafes, with prices and safety notes. That's in
  [`docs/design-notes.md`](docs/design-notes.md).
- **Code.** It wrote the controller code in Arduino C++ and in Rust, and tested the brew
  logic against a pretend kettle and scale.
- **The workshop.** Instead of a spreadsheet of pros and cons, it built a simulator we can
  both play with. You put a machine together on a workbench, brew a pot, try to break it,
  and see which design comes out on top for what you care about.

The workshop is how Dad and I are deciding. We each set the sliders, compare our top
picks, and then buy parts. Nothing has been built yet. Everything below is a starting point,
and we'll fix it when real parts disagree with it.

## Try the simulator

Open **[saedarm.github.io/CoffeePot-Simulator](https://saedarm.github.io/CoffeePot-Simulator/)**,
or download [`index.html`](index.html) and double-click it. It runs in any web browser, with
nothing to install.

Pick a design or build your own, press **Brew**, and then try breaking it: no carafe, no
water, a clogged filter. At the bottom, set what matters to you and the designs re-rank.

It's good for comparing designs, not for predicting an exact cup. Heating times are real
physics. Taste, drain speed, build hours and most prices are estimates.

## What's here

| | |
|---|---|
| `index.html` | The simulator |
| `arduino/CoffeePot/` | Arduino code for the real machine. One sketch; choose the design in `config.h` |
| `arduino/test/` | Tests of the brew logic against a pretend kettle |
| `rust/` | The same machine in Rust, for the ESP32-C6 with a kettle and the stepper pump only |
| `docs/design-notes.md` | The research: parts, prices, why 95 °C, safety |

**Status:** the code compiles and its logic tests pass. None of it has run on real hardware.

## Which settings go with which design

Set these two lines in `arduino/CoffeePot/config.h`.

| Simulator design | `HEAT` | `MOVER` | Board |
|---|---|---|---|
| Our plan (kettle, smart plug, pump) | `HEAT_PLUG` | `MOVE_STEPPER` | ESP32-C6 |
| Our plan, kettle started by hand | `HEAT_HAND` | `MOVE_STEPPER` | ESP32-C6 or Uno R4 |
| Bunn with a brain | `HEAT_TANK` | `MOVE_STEPPER` | ESP32-C6 or Uno R4 |
| Shelf and valve | `HEAT_PLUG` | `MOVE_VALVE` | ESP32-C6 |
| Any of these with a small 12 V pump | as above | `MOVE_DC` | as above |

Extras: `USE_PROBE 1` pauses the pour when a float switch says the basket is nearly full.
`USE_ARM 1` sweeps the spout with a servo.

Every design needs the scale. Both kettle designs also need the thermometer.

**Designs with no code**

- *Bunn as it comes*, *Drip maker on a timer* and *Kettle and a steady hand* don't have a
  controller.
- *Straight-through heater* is left out on purpose. A stuck controller could leave a 1500 W
  heater on with no water in it, so it needs a proper hardware cutoff designed first.
- There's no Raspberry Pi version.

## Wiring

| Part | ESP32-C6-DevKitC-1 | Uno R4 |
|---|---|---|
| TMC2209 driver STEP / DIR / EN | 18 / 19 / 20 | 3 / 4 / 5 |
| MOSFET for the 12 V pump or valve | 3 | 6 |
| MAX31865 thermometer CLK / SDO / SDI / CS | 6 / 2 / 7 / 10 | 13 / 12 / 11 / 10 |
| HX711 scale DT / SCK | 22 / 23 | 7 / 8 |
| Button to ground | 21 | 2 |
| LED, through a 330 ohm resistor to ground | 11 | A0 |
| Float switch to ground (optional) | 1 | A1 |
| Servo signal (optional) | 0 | 9 |
| Logic power for the driver and sensors | 3.3 V | 5 V |

- **Add a 10k resistor from the driver's EN pin to its logic power**, or from the MOSFET's
  gate to ground. It keeps the water off while the board starts or restarts.
- Use a logic-level MOSFET (one that switches fully on at 3.3 V for the ESP32), a diode
  across the pump or valve, and a valve that is closed when it has no power.
- Set the TMC2209 current below 1 A before connecting the pump, and leave it at 1/8
  microstepping. Put a 100 uF, 50 V capacitor across its 24 V input.
- Connect all the grounds together. Never unplug the pump motor with the 24 V on.
- The scale goes under the carafe, with the basket sitting on the carafe. The water tube
  must not touch either one.

## Load the code

1. Install the [Arduino IDE](https://www.arduino.cc/en/software).
2. In **Boards Manager**, install **esp32** by Espressif, or **Arduino UNO R4 Boards**.
3. Open `arduino/CoffeePot/CoffeePot.ino`. Choose **ESP32C6 Dev Module** or your Uno R4.
4. Edit `config.h`, then press Upload. Open the Serial Monitor at 115200.
   On the ESP32-C6, if you use the USB port marked "USB" and see nothing, turn on
   **Tools > USB CDC On Boot**.
5. Only for `HEAT_PLUG`: copy `secrets.example.h` to `secrets.h` and add your Wi-Fi name and
   password. Git ignores that file, so the password stays off GitHub.
6. Only for `USE_ARM` on an Uno R4: install the **Servo** library.

## First runs, in this order

1. **Sensors.** Leave `HEAT` on `HEAT_HAND`. Check that the thermometer reads room
   temperature and the raw scale number moves when you press on it.
2. **Scale.** Copy the raw number with nothing on it into `SCALE_ZERO_RAW`. Add a known
   weight: `(raw - zero) / grams` is `SCALE_COUNTS_PER_G`. Then weigh the empty carafe,
   basket, filter and dry coffee together for `SETUP_G`. It won't start until this is right.
3. **Cold water.** Hold the button while the board powers up. Water now moves only while the
   button is down. Adjust `STEPS_PER_ML` or `FULL_FLOW_ML_MIN` until the scale climbs at
   about 300 g a minute. If the pump runs backwards, swap the two wires of one motor coil
   with the power off. Power-cycle to leave this mode.
4. **Hot water, no coffee.** Press the button only *after* the kettle has clicked off. In
   this mode the code can't check that for you.
5. **Smart plug.** In the Shelly app, set it to stay **off** after a power cut. Give it a
   fixed address and put that in `PLUG_IP`.
6. **Coffee.** Stay with it for the first few pots.

LED: on = brewing, slow blink = press the kettle lever, fast blink = fault (the Serial
Monitor says which). The button starts, stops, and clears.

## Safety

- Don't open the kettle or wire household voltage. The smart plug does all the switching.
- Use a GFCI outlet, and keep the electronics away from steam.
- Check there is water in the kettle every time. The lever stays down after a brew, so the
  button could heat it empty.
- Don't run it with nobody home.

## Next steps

1. **Decide.** Each of you sets the sliders in the simulator, then compare the top three.
2. **Answer two questions before buying**
   - Which Bunn model is it? Can a tube feed cold water into its top without opening it up?
   - Are the KPHM400-ST pump and its tube rated for near-boiling water and for food? This
     only matters for the kettle designs. With the Bunn the pump touches cold water, so it
     just needs to be food-safe.
3. **Try the Bunn idea for free.** Pour cold water in slowly, about 300 ml a minute, and see
   whether hot coffee comes out just as slowly. If it does, the pump can do the pouring. Many home Bunns hold the
   water back until the lid closes, so check how yours behaves.
4. **Buy the parts every design shares:** controller board, scale parts, button, LED.
5. **Work through the first runs above**, and fix the code where real life disagrees.
6. **Put real numbers into the simulator:** measured flow, drain time and prices.

## Run the logic tests

    cd arduino/test
    g++ -std=c++17 -o test_brew test_brew.cpp && ./test_brew
