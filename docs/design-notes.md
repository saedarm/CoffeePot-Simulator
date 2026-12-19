# Automatic pour over coffee controller

*December 17, 2026. Revised the same day while writing the firmware: the board is now specifically the ESP32-C6, the kettle stops at 95 °C instead of boiling, and the drip step is timed.*

## Recommendation

Use an **ESP32-C6 dev board** (ESP32-C6-DevKitC-1) as the controller. It drives the pump through a **TMC2209 stepper driver** and turns the kettle on and off through a **Shelly Plug US Gen4** smart plug over Wi-Fi. Nobody opens the kettle or wires mains voltage.

The kettle and pump both look workable, with two things to settle before buying:

1. **Pump:** no published liquid-temperature limit or food-contact rating was found for the KPHM400-ST or its tube. Ask the seller, or Kamoer.
2. **Kettle:** its switch must be a physical lever. A smart plug probably can't start a kettle with electronic buttons.

Claims marked † are general engineering knowledge that was not looked up for this report. Calculations are our own.

## How it fits together

```
Wall (GFCI) ── Shelly plug ── kettle
                  ▲ Wi-Fi: on/off, read watts
                  │
24 V supply ─┬─ TMC2209 driver ── pump motor
             │      ▲ STEP / DIR / EN
             └─ 24→5 V buck ── ESP32 ── temperature probe in kettle
                                  ├──── load cell under carafe
                                  └──── start/stop button, LED
```

## Parts

| Part | Pick | Price checked | Notes |
|---|---|---|---|
| Controller | ESP32-C6-DevKitC-1 | Not checked | Roughly $8-20† |
| Pump driver | TMC2209 breakout | $8.95 at [Adafruit](https://www.adafruit.com/product/6121) | Out of stock there when checked; other makers sell them |
| Kettle switch | [Shelly Plug US Gen4](https://us.shelly.com/products/shelly-plug-us-gen4-white) | $24.99, in stock | 15 A / 1800 W resistive, UL-certified, measures power |
| Pump | KPHM400-ST | $71.99 on [eBay](https://www.ebay.com/itm/366206608136) | Listing doesn't say a driver is included; assume not |
| Power | 24 V, 3 A enclosed supply | Not checked | Roughly $15-20† |
| 24 V to 5 V buck converter | Any decent module | Not checked | Roughly $3-15† |
| Temperature | PT100 probe + MAX31865, or food-grade stainless NTC | Not checked | See Sensors |
| Carafe scale | 5 kg load cell + HX711 | Not checked | Roughly $10† |
| Basket and carafe | [Melitta 52 oz pour-over set](https://shoponline.melitta.com/products/pour-over-coffeemaker-glass-carafe-set-52oz) | $25.99 list | Sold out at Melitta when checked; takes #6 filters |

## Controller options

| Board | Verdict† |
|---|---|
| **ESP32** | Best fit. Built-in Wi-Fi, hardware-timed step pulses, 3.3 V logic. Arduino C++ or Rust |
| Raspberry Pi Pico 2 W | Close second. Excellent step timing and good Rust support; fewer ready-made stepper and Home Assistant pieces |
| Arduino Uno R4 WiFi | Works and is beginner-friendly, but costs more for no gain here |
| Raspberry Pi | Runs C# and Go directly, but Linux can't guarantee step timing. Overkill |

There is a precedent: [PourFection](https://hackaday.io/project/191464-pourfection) is an ESP32 that pumps water from a boiled kettle onto coffee. It used a different type of pump and posted no code. Its custom circuit board shorted and killed the ESP32, so the demo ran on a breadboard. Start with breakout boards.

**Software caution.** ESPHome's stepper support may be too slow for full pump speed†. At an assumed 1.8° motor and 1/8 microstepping, 400 rpm is about 10,700 steps per second. Use Arduino with FastAccelStepper, or Rust with a hardware pulse peripheral.

## Pump and driver

- The stepper version is rated [24 V, 1 A](https://m.media-amazon.com/images/I/A1at7U9PyNL.pdf). The 0.3 A figure seen online is for the 24 V DC-motor versions.
- Flow is about 400 ml/min at 400 rpm, or roughly 1 ml per turn. That was measured with 20 °C water, so calibrate with hot water.
- The data sheet says to ramp the speed up and down, because jumping to full speed can lose steps.
- The TMC2209 breakout accepts [5-29 V on the motor side, 3-5 V logic, and up to 2 A per coil](https://www.adafruit.com/product/6121). Start the current limit near 0.8 A and never exceed 1 A. Turning the dial fully up gives 2 A, double the motor's rating.
- DRV8825 is a louder fallback†. TB6600 is bulky and its inputs prefer 5 V†.

**Wiring notes†**

- Put a 100 µF, 50 V capacitor across the driver's 24 V input.
- Connect all grounds together.
- Hold EN high by default so the pump stays off while the ESP32 boots.
- Never unplug the motor while the driver is powered.

## Don't pump at a full boil

At 100 °C, any suction makes water flash to vapor, and the pump can lose its prime. At 96 °C there is roughly 1.4 m of suction margin, which is ample. That also suits coffee: the usual brewing target is about 195-205 °F (90-96 °C)†.

So change "boils, then pumps" to **"heat to 95 °C, kettle off, then pump."** Stopping early beats boiling and waiting: a double-wall kettle holds its heat, so cooling from a boil could take five minutes or more. The kettle's lever also normally stays down, ready for the next brew.

- Mount the pump at or below the kettle's waterline, on a short suction tube.
- Run some hot water through first. A cold meter of tube could cool the first 100 ml by about 11 °C.
- We found nobody running this exact pump with near-boiling water. Test it with plain water before building around it.

## Starting the kettle

Nothing independent was found on the Yoochu model, and Amazon's page could not be read. Most kettles of this type use a lever that pops off at the boil†. If this one does:

1. Fill the kettle and press the lever while the plug is off.
2. The ESP32 turns the plug on.
3. At 95 °C the ESP32 turns the plug off. The lever stays down, so the next brew needs only the button.

Because the lever stays down, the button could heat an empty kettle. Check the water every time. The kettle's own shutoff still matters as a backup.

**Test on arrival:** with the plug off and the lever down, turn the plug on. The kettle must heat, then click off by itself with the pump tube in place. Steam escaping around the tube can stop the shutoff from working. Also look for a UL or ETL mark.

Boiling 1.5 L from 20 °C takes about 6.2-6.6 minutes at 1500 W.

**Why not a relay?** The kettle draws 12.5 A. Many hobby relay boards are rated 10 A†, and the [IoT Relay](https://www.pishop.us/product/iot-power-relay-version-2/) ($46.75) has a 12 A breaker.

## Sensors

- **Temperature:** skip the cheap waterproof DS18B20. Its ±0.5 °C accuracy ends at 85 °C, and many cables aren't made for boiling water†.
- **Load cell under the carafe:** the most useful feedback. It measures water actually delivered and shows when flow has stopped.

## Filter basket and carafe

**Pour-over set (recommended).** The Melitta set has a 52 oz glass carafe with a cone that sits directly on it. Ten 5 oz cups is 50 oz, so it just fits. Match "52 oz" and "#6 filter" if buying from another store.

**Donor coffee maker.** The one checked, a [Mr. Coffee 12-cup](https://www.walmart.com/ip/598719804), was $38.99 from a third-party seller, more than the Melitta set. Its auto-pause valve could stay shut outside the machine and flood the basket. If you already own one, leave it whole and unplugged and run the pump tube to its shower head.

Chemex, Bodum and Hario prices were not confirmed.

**Spreading the water.** A single fixed stream tends to dig a hole in the grounds. Use a perforated stainless disc on the bed, or a capped food-grade tube with several small downward holes.

## Starting recipe

| Step | Setting |
|---|---|
| Water and coffee | 1,500 ml and 82 g (55 g/L) |
| Bloom | 200 ml at 400 ml/min, then wait 45 s |
| Main pour | 1,300 ml at 300 ml/min (4:20) |
| Total | Pump stops at 5:35; done around 6:30 |
| Yield | About 45 oz, because the grounds hold water |

A full 50 oz in the carafe needs about 1,660 ml. That leaves almost nothing spare in a 1.7 L kettle, so plan on nine cups. Start the main pour at 300 ml/min, since 400 may overflow the cone. Measure how fast the cone drains with real grounds.

## Control logic

```
IDLE    start pressed, carafe present and empty
HEAT    plug on; if no power draw in 10 s → "press the kettle lever"
        until probe reads 95 °C
SETTLE  plug off; confirm 0 W and water at 90-97 °C
PRIME   pump slowly until the carafe scale sees water
BLOOM   200 ml, wait 45 s
POUR    ramp to 300 ml/min until target weight
DRIP    wait 75 s (the cone sits on the carafe, so weight can't show draining)
DONE
FAULT   plug off, pump off
```

Go to FAULT on a stop press, a sensor failure, a missing carafe, no weight gain for about 10 s while pumping, or maximum run time.

Tare the scale with the carafe and loaded basket on it, so it reads total water poured.

## Safety

- Run the pump **only** when the plug is off and reading near 0 W. Otherwise it could empty a kettle that is still heating.
- Set a 10-minute cutoff **inside the plug**, so a crashed ESP32 still ends with the kettle off. Set the plug to stay off after a power cut, and test both.
- Use a GFCI outlet. No power strip, and nothing else large on that circuit.
- Leave 100-150 ml in the kettle.
- Keep the tube outlet above the highest water level in the basket and vent it, so it can't siphon.
- Keep the plug and electronics away from steam. The Shelly is rated for 30-70% humidity.
- Stay in the room while it runs.

## Build order

1. Get the pump's liquid-temperature and food-contact answers.
2. Run the pump from the ESP32 with cold water, then 96 °C water. Calibrate ml per turn.
3. Start the kettle by hand, with the controller only sensing temperature and pumping.
4. Add the scale, then the smart plug.

## Sources

- [KPHM400 data sheet](https://m.media-amazon.com/images/I/A1at7U9PyNL.pdf)
- [Pump listing, eBay](https://www.ebay.com/itm/366206608136) (stored copy from November 8, 2026)
- [TMC2209 breakout, Adafruit](https://www.adafruit.com/product/6121)
- [Shelly Plug US Gen4](https://us.shelly.com/products/shelly-plug-us-gen4-white)
- [IoT Relay v2, PiShop](https://www.pishop.us/product/iot-power-relay-version-2/)
- [PourFection, Hackaday.io](https://hackaday.io/project/191464-pourfection)
- [Melitta 52 oz set](https://shoponline.melitta.com/products/pour-over-coffeemaker-glass-carafe-set-52oz)
- [Mr. Coffee 12-cup, Walmart](https://www.walmart.com/ip/598719804)
