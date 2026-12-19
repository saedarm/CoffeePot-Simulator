// CoffeePot: pours coffee by weight. Settings are in config.h, the brew steps
// and fault checks in Brew.h, and this file talks to the hardware.
//
// Boards: ESP32-C6-DevKitC-1, or Arduino Uno R4 (without the smart plug).
// No extra libraries to install, except "Servo" for USE_ARM on an Uno R4.

#include <SPI.h>
#include "config.h"
#include "Brew.h"

#if HEAT == HEAT_PLUG && !defined(ARDUINO_ARCH_ESP32)
#error "The smart plug needs an ESP32 board. On an Uno R4 use HEAT_HAND or HEAT_TANK."
#endif
#if HEAT == HEAT_TANK && MOVER == MOVE_VALVE
#error "A hot tank already works by gravity. Use a pump with HEAT_TANK."
#endif
#if HEAT == HEAT_PLUG && !__has_include("secrets.h")
#error "Copy secrets.example.h to secrets.h and fill in your Wi-Fi details."
#endif

Brew brew({(Heat)HEAT, MOVER == MOVE_STEPPER, TARGET_G, BLOOM_G, BLOOM_WAIT_S, POUR_ML_MIN,
           HEAT_TO_C, SETUP_G, (float)PLUG_CUTOFF_S});
bool pumpTest = false;

// --------------------------------------------------------------- watchdog
// Restarts the board if loop() hangs. The resistors on the EN pin and the
// MOSFET gate keep the water off while it restarts.

#if defined(ARDUINO_ARCH_ESP32)
#include <esp_task_wdt.h>
void watchdogStart() {
  esp_task_wdt_config_t c = {};
  c.timeout_ms = 3000;
  c.trigger_panic = true;
  if (esp_task_wdt_reconfigure(&c) != ESP_OK) esp_task_wdt_init(&c);
  esp_task_wdt_add(NULL);
}
void watchdogFeed() { esp_task_wdt_reset(); }
#else
#include <WDT.h>
void watchdogStart() { WDT.begin(3000); }
void watchdogFeed() { WDT.refresh(); }
#endif

// ----------------------------------------------------------- moving water

#if MOVER == MOVE_STEPPER
// Step pulses come from PWM hardware, so a busy loop can't make them stutter.
#if !defined(ARDUINO_ARCH_ESP32)
#include <pwm.h>
PwmOut stepPwm(STEP_PIN);
#endif

void moverBegin() {
  digitalWrite(EN_PIN, HIGH);  // off; EN is active low
  pinMode(EN_PIN, OUTPUT);
  digitalWrite(EN_PIN, HIGH);
  pinMode(DIR_PIN, OUTPUT);
  digitalWrite(DIR_PIN, LOW);
#if defined(ARDUINO_ARCH_ESP32)
  ledcAttach(STEP_PIN, 1000, 10);
  ledcWrite(STEP_PIN, 0);
#else
  stepPwm.begin(1000.0f, 50.0f);
#endif
}

void moverSet(float target, float dt, bool cutNow) {
  static float flow = 0;
  static uint32_t lastHz = 0;
  float change = 300 * dt;  // ramp: 0 to 300 ml/min in one second
  flow = cutNow ? 0 : flow + constrain(target - flow, -change, change);
  uint32_t hz = flow / 60 * STEPS_PER_ML;
  if (hz < 100) {
    digitalWrite(EN_PIN, HIGH);
    if (lastHz) {
#if defined(ARDUINO_ARCH_ESP32)
      ledcWrite(STEP_PIN, 0);
#endif
      lastHz = 0;
    }
    return;
  }
  // Skip changes too small to matter.
  if (hz > lastHz + lastHz / 100 || hz + lastHz / 100 < lastHz) {
#if defined(ARDUINO_ARCH_ESP32)
    ledcChangeFrequency(STEP_PIN, hz, 10);
    ledcWrite(STEP_PIN, 512);
#else
    uint32_t us = 1000000UL / hz;
    stepPwm.period_us(us);
    stepPwm.pulseWidth_us(us / 2);
#endif
    lastHz = hz;
  }
  digitalWrite(EN_PIN, LOW);
}

#else  // DC pump or valve: fully on or fully off, in bursts to slow the average

void moverBegin() {
  digitalWrite(MOSFET_PIN, LOW);
  pinMode(MOSFET_PIN, OUTPUT);
  digitalWrite(MOSFET_PIN, LOW);
}

void moverSet(float target, float, bool) {
  const uint32_t window = 3000;
  float share = min(1.0f, target / FULL_FLOW_ML_MIN);
  digitalWrite(MOSFET_PIN, target > 0 && millis() % window < share * window);
}
#endif

// ----------------------------------------------------------------- sensors

// HX711 scale amplifier. Keeps the middle of the last three readings.
long scaleRaw = 0;
float readScale() {
  static long last[3];
  static int count = 0;
  static uint32_t at = 0;
  if (digitalRead(SCALE_DT_PIN) == LOW) {
    uint32_t bits = 0;
    noInterrupts();  // a clock pulse longer than 60 us would switch the chip off
    for (int i = 0; i < 25; i++) {
      digitalWrite(SCALE_SCK_PIN, HIGH);
      delayMicroseconds(1);
      if (i < 24) bits = bits << 1 | digitalRead(SCALE_DT_PIN);
      digitalWrite(SCALE_SCK_PIN, LOW);
      delayMicroseconds(1);
    }
    interrupts();
    long v = (int32_t)(bits << 8) >> 8;
    // These values mean a disconnected load cell or chip.
    if (v != 0x7FFFFF && v != -0x800000 && v != 0 && v != -1) {
      last[count % 3] = v;
      if (++count > 300) count -= 297;
      at = millis();
      long a = last[0], b = last[1], c = last[2];
      scaleRaw = max(min(a, b), min(max(a, b), c));
    }
  }
  if (count < 3 || millis() - at > 1000) return NAN;
  return (scaleRaw - SCALE_ZERO_RAW) / SCALE_COUNTS_PER_G;
}

#if HEAT != HEAT_TANK
// PT100 thermometer on a MAX31865.
void rtdTransfer(uint8_t *buf, int n) {
  SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE1));
  digitalWrite(RTD_CS_PIN, LOW);
  for (int i = 0; i < n; i++) buf[i] = SPI.transfer(buf[i]);
  digitalWrite(RTD_CS_PIN, HIGH);
  SPI.endTransaction();
}

void rtdBegin() {
  // Bias on, continuous readings, clear faults, 60 Hz filter.
  uint8_t cfg[2] = {0x80, (uint8_t)(0xC2 | (RTD_3_WIRE ? 0x10 : 0))};
  rtdTransfer(cfg, 2);
}

float readWater() {
  static float value = NAN;
  static uint32_t at = 0, tried = 0;
  if (millis() - tried >= 200) {
    tried = millis();
    uint8_t b[3] = {0x01, 0, 0};
    rtdTransfer(b, 3);
    uint16_t word = b[1] << 8 | b[2];
    float c = pt100C((word >> 1) * RTD_REF_OHMS / 32768);
    if (!(word & 1) && c >= 1 && c <= 115) {
      value = c;
      at = millis();
    } else {
      rtdBegin();
      if (millis() - at > 1000) value = NAN;  // ride out one bad reading
    }
  }
  return value;
}
#endif

// -------------------------------------------------- Shelly plug (ESP32 only)

volatile bool wantHeat = false;
volatile bool plugOn = false;
volatile float plugWatts = 0;
volatile uint32_t plugAt = 0;  // millis() of the last good reading; 0 = never

#if HEAT == HEAT_PLUG
#include <HTTPClient.h>
#include <WiFi.h>
#include "secrets.h"

bool plugGet(const String &call, String *reply = nullptr) {
  HTTPClient http;
  http.setConnectTimeout(2000);
  http.setTimeout(2000);
  if (!http.begin("http://" PLUG_IP "/rpc/" + call)) return false;
  bool ok = http.GET() == 200;
  if (ok && reply) *reply = http.getString();
  http.end();
  return ok;
}

// Runs beside loop(), so a slow network never holds up the pump or the button.
void plugTask(void *) {
  bool switchedOn = false, knownOff = false;
  for (;;) {
    if (WiFi.status() == WL_CONNECTED) {
      if (wantHeat && !switchedOn) {
        // Sent once per brew, so the plug's own cutoff is never extended.
        knownOff = false;
        switchedOn = plugGet("Switch.Set?id=0&on=true&toggle_after=" + String(PLUG_CUTOFF_S));
      } else if (!wantHeat) {
        switchedOn = false;
        if (!knownOff) plugGet("Switch.Set?id=0&on=false");
      }
      String reply;
      bool on;
      float watts;
      if (plugGet("Switch.GetStatus?id=0", &reply) && parsePlug(reply.c_str(), on, watts)) {
        knownOff = !on;
        plugOn = on;
        plugWatts = watts;
        uint32_t now = millis();
        plugAt = now ? now : 1;
      }
    }
    delay(1000);
  }
}
#endif

// -------------------------------------------------------------- swinging arm

#if USE_ARM
#if !defined(ARDUINO_ARCH_ESP32)
#include <Servo.h>
Servo arm;
#endif
void armBegin() {
#if defined(ARDUINO_ARCH_ESP32)
  ledcAttach(SERVO_PIN, 50, 14);
#else
  arm.attach(SERVO_PIN);
#endif
}
void armSweep(bool moving) {
  static float phase = 0;
  if (moving) phase += 0.03f;  // about 4 seconds there and back
  int us = 1500 + 250 * sinf(phase);
#if defined(ARDUINO_ARCH_ESP32)
  ledcWrite(SERVO_PIN, us * 16384L / 20000);
#else
  arm.writeMicroseconds(us);
#endif
}
#endif

// -------------------------------------------------------------------- main

void setup() {
  moverBegin();  // water off before anything else
  Serial.begin(115200);
  pinMode(LED_PIN, OUTPUT);
  pinMode(BUTTON_PIN, INPUT_PULLUP);
  pinMode(PROBE_PIN, INPUT_PULLUP);
  pinMode(SCALE_DT_PIN, INPUT_PULLUP);
  pinMode(SCALE_SCK_PIN, OUTPUT);
  digitalWrite(SCALE_SCK_PIN, LOW);
#if HEAT != HEAT_TANK
  pinMode(RTD_CS_PIN, OUTPUT);
  digitalWrite(RTD_CS_PIN, HIGH);
#if defined(ARDUINO_ARCH_ESP32)
  SPI.begin(SCK_PIN, MISO_PIN, MOSI_PIN, -1);
#else
  SPI.begin();
#endif
  rtdBegin();
#endif
#if USE_ARM
  armBegin();
#endif
  delay(50);
  // Button held during power-up = pump test, until the next power cycle.
  pumpTest = digitalRead(BUTTON_PIN) == LOW;
#if HEAT == HEAT_PLUG
  WiFi.mode(WIFI_STA);
  WiFi.begin(WIFI_SSID, WIFI_PASSWORD);
  xTaskCreate(plugTask, "plug", 8192, nullptr, 1, nullptr);
#endif
  watchdogStart();
}

void loop() {
  static uint32_t tick = 0, previous = micros(), nextAt = 0;
  static State shown = State::Idle;
  static int held = 0;

  watchdogFeed();
  if ((int32_t)(millis() - nextAt) < 0) {
    delay(1);
    return;
  }
  nextAt = millis() + 20;
  uint32_t now = micros();
  float dt = (now - previous) / 1e6f;
  previous = now;
  tick++;

  Inputs in = {};
  held = digitalRead(BUTTON_PIN) == LOW ? min(held + 1, 100) : 0;
  in.pressed = held == 3;  // held for 60 ms; counts once
  in.scaleG = readScale();
#if HEAT == HEAT_TANK
  in.waterC = NAN;
#else
  in.waterC = readWater();
#endif
#if USE_PROBE
  in.basketHigh = digitalRead(PROBE_PIN) == LOW;
#endif
  uint32_t at = plugAt;
  in.plugKnown = at && millis() - at < 5000;
  in.plugOn = plugOn;
  in.plugWatts = plugWatts;

  Outputs out;
  if (pumpTest) {
    // Heater stays off; water moves only while the button is down.
    out = {false, held ? POUR_ML_MIN : 0, Led::On};
  } else {
    out = brew.step(dt, in);
  }
  wantHeat = out.heat;
  moverSet(out.flowMlMin, dt, brew.state == State::Fault);
#if USE_ARM
  armSweep(out.flowMlMin > 0);
#endif

  bool lit = out.led == Led::On || (out.led == Led::Slow && tick % 50 < 25) ||
             (out.led == Led::Fast && tick % 10 < 5);
  digitalWrite(LED_PIN, lit);

  if (brew.state != shown) {
    shown = brew.state;
    Serial.print("--> ");
    Serial.print(stateName(shown));
    if (shown == State::Fault) {
      Serial.print(": ");
      Serial.print(brew.fault);
    }
    Serial.println();
  }
  if (tick % 50 == 0) {
    Serial.print(pumpTest ? "PUMP TEST" : stateName(shown));
    Serial.print("  water ");
    Serial.print(in.waterC);
    Serial.print(" C  scale ");
    Serial.print(in.scaleG);
    Serial.print(" g  raw ");
    Serial.print(scaleRaw);
#if HEAT == HEAT_PLUG
    Serial.print("  plug ");
    if (in.plugKnown) {
      Serial.print(in.plugOn ? "on " : "off ");
      Serial.print(in.plugWatts);
      Serial.print(" W");
    } else {
      Serial.print("not answering");
    }
#endif
    Serial.println();
  }
}
