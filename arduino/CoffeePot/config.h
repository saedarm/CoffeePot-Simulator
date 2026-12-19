// Everything you might need to change is in this file.
#pragma once

// ---------------------------------------------------------- which machine?

#define HEAT_PLUG 1   // kettle on a Shelly smart plug (ESP32 boards only)
#define HEAT_HAND 2   // kettle you switch on; press the button once it clicks off
#define HEAT_TANK 3   // Bunn-style tank that is always hot; we push cold water in

#define MOVE_STEPPER 1  // squeeze pump on a TMC2209 driver
#define MOVE_DC 2       // small 12 V pump on a MOSFET
#define MOVE_VALVE 3    // kettle on a shelf, normally-closed valve on a MOSFET

// Start with HEAT_HAND for the first tests, whatever you end up building.
#define HEAT HEAT_HAND
#define MOVER MOVE_STEPPER

#define USE_PROBE 0  // 1 = float switch near the top of the basket
#define USE_ARM 0    // 1 = servo that sweeps the spout around

// ----------------------------------------------------------------- recipe

const float TARGET_G = 1500;     // water to pour (1 g = 1 ml), about 10 cups
const float BLOOM_G = 200;       // first splash, to wet the grounds
const float BLOOM_WAIT_S = 45;
const float POUR_ML_MIN = 300;
const float HEAT_TO_C = 95;      // the smart plug goes off here (203 F)

// ------------------------------------------------------------ calibration
// The numbers to copy come from the Serial Monitor. See the README.

const long SCALE_ZERO_RAW = 0;          // "raw" with nothing on the scale
const float SCALE_COUNTS_PER_G = 400;   // (raw - zero) / grams of a known weight
const float SETUP_G = 700;              // empty carafe + basket + filter + dry coffee

const float STEPS_PER_ML = 1600;        // stepper pump: 200 steps x 8 / 1 ml per turn
const float FULL_FLOW_ML_MIN = 900;     // DC pump or valve: flow when fully on

const float RTD_REF_OHMS = 430;         // resistor on a PT100 MAX31865 board
const bool RTD_3_WIRE = true;

// ------------------------------------------------- Shelly plug (HEAT_PLUG)

#define PLUG_IP "192.168.1.50"
const int PLUG_CUTOFF_S = 600;  // the plug switches itself off after this
// Wi-Fi name and password go in secrets.h (copy secrets.example.h).

// ------------------------------------------------------------------- pins

#if defined(ARDUINO_ARCH_ESP32)  // ESP32-C6-DevKitC-1
const int STEP_PIN = 18, DIR_PIN = 19, EN_PIN = 20;       // stepper driver
const int MOSFET_PIN = 3;                                 // DC pump or valve
const int SCK_PIN = 6, MISO_PIN = 2, MOSI_PIN = 7, RTD_CS_PIN = 10;  // MAX31865
const int SCALE_DT_PIN = 22, SCALE_SCK_PIN = 23;          // HX711
const int BUTTON_PIN = 21, LED_PIN = 11, PROBE_PIN = 1, SERVO_PIN = 0;
#else  // Arduino Uno R4 (Minima or WiFi)
const int STEP_PIN = 3, DIR_PIN = 4, EN_PIN = 5;
const int MOSFET_PIN = 6;
const int SCK_PIN = 13, MISO_PIN = 12, MOSI_PIN = 11, RTD_CS_PIN = 10;
const int SCALE_DT_PIN = 7, SCALE_SCK_PIN = 8;
const int BUTTON_PIN = 2, LED_PIN = A0, PROBE_PIN = A1, SERVO_PIN = 9;
#endif
