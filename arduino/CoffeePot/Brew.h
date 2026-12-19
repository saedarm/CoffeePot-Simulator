// The brew steps and fault checks. No hardware code in here, so it can be
// tested on a computer: see arduino/test.
#pragma once
#include <math.h>
#include <stdlib.h>
#include <string.h>

enum class Heat { Plug = 1, Hand = 2, Tank = 3 };

enum class State { Idle, Heating, Settle, Prime, Bloom, BloomWait, Pour, Drip, Done, Fault };

enum class Led { Off, On, Slow, Fast };

struct Recipe {
  Heat heat;
  bool stepper;  // pumped volume is only known well for the stepper pump
  float targetG, bloomG, bloomWaitS, pourMlMin, heatToC, setupG, plugCutoffS;
};

struct Inputs {
  bool pressed;         // true for one step per button press
  float waterC;         // NAN if the sensor failed
  float scaleG;         // NAN if the sensor failed
  bool plugKnown;       // a fresh reading came from the plug
  bool plugOn;
  float plugWatts;
  bool basketHigh;      // the probe says the basket is nearly full
};

struct Outputs {
  bool heat;
  float flowMlMin;
  Led led;
};

class Brew {
 public:
  explicit Brew(const Recipe &recipe) : r(recipe) {}

  State state = State::Idle;
  const char *fault = "";

  float poured(float scaleG) const { return scaleG - tare; }
  bool pumping() const {
    return state == State::Prime || state == State::Bloom || state == State::Pour;
  }

  Outputs step(float dt, const Inputs &in) {
    inState += dt;
    State before = state;
    advance(dt, in);
    if (state != before) {
      inState = stall = high = 0;
      paused = false;
      entryG = in.scaleG;
    }
    float flow = 0;
    if (state == State::Prime) flow = r.pourMlMin / 2;
    if (state == State::Bloom || state == State::Pour) flow = paused ? 0 : r.pourMlMin;
    pumpedMl += flow / 60 * dt;

    Led led = Led::On;
    if (state == State::Idle || state == State::Done) led = Led::Off;
    if (state == State::Fault) led = Led::Fast;
    if (state == State::Heating && !kettleSeen && inState > 5) led = Led::Slow;
    return {state == State::Heating, flow, led};
  }

 private:
  Recipe r;
  float inState = 0, stall = 0, high = 0, plugLost = 0;
  float tare = 0, entryG = 0, pumpedMl = 0, progressG = 0;
  bool kettleSeen = false, paused = false;

  void fail(const char *why) {
    fault = why;
    state = State::Fault;
  }

  bool setupOk(float g) {
    if (isnan(g)) return fail("scale not reading"), false;
    if (fabsf(g - r.setupG) > 75)
      return fail("carafe missing or not empty, or the scale needs calibrating"), false;
    return true;
  }

  void startPouring(float g) {
    if (!setupOk(g)) return;
    tare = g;
    pumpedMl = progressG = 0;
    state = State::Prime;
  }

  void start(const Inputs &in) {
    kettleSeen = false;
    plugLost = 0;
    if (!setupOk(in.scaleG)) return;
    if (r.heat == Heat::Tank) return startPouring(in.scaleG);
    if (isnan(in.waterC)) return fail("thermometer not reading");
    if (r.heat == Heat::Hand) {
      state = State::Settle;
      return;
    }
    if (!in.plugKnown) return fail("smart plug not answering");
    state = State::Heating;
  }

  // Checks for whenever water moves. Returns grams poured, or NAN on a fault.
  float checkPouring(const Inputs &in) {
    if (in.plugKnown && (in.plugOn || in.plugWatts >= 5))
      return fail("the kettle had power while water was moving"), NAN;
    if (isnan(in.scaleG)) return fail("scale not reading"), NAN;
    float g = poured(in.scaleG);
    if (g < -30) return fail("carafe removed"), NAN;
    return g;
  }

  // While the water is meant to be off, the weight must not climb.
  bool checkStopped(const Inputs &in) {
    if (isnan(in.scaleG)) return true;
    if (poured(in.scaleG) < -30) return fail("carafe removed"), false;
    if (in.scaleG - entryG > 40) return fail("water will not stop: valve or siphon"), false;
    return true;
  }

  void advance(float dt, const Inputs &in) {
    if (in.pressed) {
      if (state == State::Idle) start(in);
      else if (state == State::Done || state == State::Fault) state = State::Idle;
      else fail("stopped by the button");
      return;
    }
    switch (state) {
      case State::Idle:
      case State::Done:
      case State::Fault:
        return;

      case State::Heating:
        if (isnan(in.waterC)) return fail("thermometer not reading");
        if (in.waterC >= r.heatToC) {
          state = State::Settle;
          return;
        }
        if (inState > r.plugCutoffS) return fail("the kettle took too long");
        if (!in.plugKnown) {
          plugLost += dt;
          if (plugLost > 15) fail("smart plug not answering");
          return;
        }
        plugLost = 0;
        if (in.plugOn && in.plugWatts > 500) kettleSeen = true;
        else if (kettleSeen && in.plugWatts < 50) fail("the kettle stopped early");
        return;

      case State::Settle: {
        if (isnan(in.waterC)) return fail("thermometer not reading");
        bool off = r.heat == Heat::Hand || (in.plugKnown && !in.plugOn && in.plugWatts < 5);
        if (in.waterC < 90) return fail("water too cold");
        if (in.waterC <= 97 && off) return startPouring(in.scaleG);
        if (inState > 900) fail(off ? "water did not cool" : "could not confirm the plug is off");
        return;
      }

      case State::Prime: {
        float g = checkPouring(in);
        if (isnan(g)) return;
        if (g >= 5) {
          progressG = g;
          state = State::Bloom;
        } else if (inState > 60) {
          fail("no water reached the basket");
        }
        return;
      }

      case State::Bloom:
      case State::Pour: {
        float g = checkPouring(in);
        if (isnan(g)) return;
        if (state == State::Bloom && g >= r.bloomG) {
          state = State::BloomWait;
          return;
        }
        if (g >= r.targetG) {
          state = State::Drip;
          return;
        }
        // Basket nearly full: hold until it has been clear for 3 seconds.
        if (in.basketHigh) {
          paused = true;
          high = 0;
        } else if (paused && (high += dt) > 3) {
          paused = false;
        }
        if (paused) {
          if ((held += dt) > 180) fail("basket is not draining: clogged filter?");
          return;
        }
        held = 0;
        if (g >= progressG + 3) {
          progressG = g;
          stall = 0;
        } else if ((stall += dt) > 10) {
          return fail("water stopped flowing");
        }
        if (r.stepper && pumpedMl > g * 1.4f + 100)
          fail("pumped far more than the scale saw: leak?");
        return;
      }

      case State::BloomWait:
        if (checkStopped(in) && inState >= r.bloomWaitS) state = State::Pour;
        return;

      // Timed, because the basket sits on the carafe: water draining from one
      // to the other does not change the weight.
      case State::Drip:
        if (checkStopped(in) && inState >= 75) state = State::Done;
        return;
    }
  }
  float held = 0;
};

inline const char *stateName(State s) {
  static const char *const names[] = {"Idle", "Heating", "Settle", "Prime", "Bloom",
                                      "BloomWait", "Pour", "Drip", "Done", "Fault"};
  return names[(int)s];
}

// PT100 resistance to degrees C, for 0 C and up.
inline float pt100C(float ohms) {
  const float A = 3.9083e-3f, B = -5.775e-7f;
  float x = ohms / 100 - 1, t = x / A;
  for (int i = 0; i < 5; i++) t = x / (A + B * t);
  return t;
}

// Reads the two fields we need from Shelly's Switch.GetStatus reply.
inline bool parsePlug(const char *json, bool &on, float &watts) {
  const char *o = strstr(json, "\"output\":"), *w = strstr(json, "\"apower\":");
  if (!o || !w) return false;
  for (o += 9; *o == ' ';) o++;
  on = strncmp(o, "true", 4) == 0;
  if (!on && strncmp(o, "false", 5) != 0) return false;
  char *end;
  watts = strtof(w + 9, &end);
  return end != w + 9;
}
