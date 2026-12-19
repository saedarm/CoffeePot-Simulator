// Runs the brew logic against a pretend kettle, pump and scale.
//   g++ -std=c++17 -o test_brew test_brew.cpp && ./test_brew
#include <cstdio>
#include <initializer_list>
#include "../CoffeePot/Brew.h"

static int failures = 0;
#define CHECK(x) \
  do { if (!(x)) { failures++; printf("FAILED line %d: %s\n", __LINE__, #x); } } while (0)

const float DT = 0.02f;

struct Rig {
  Recipe r;
  Brew brew;
  float waterC = 20, kettleMl = 1700, carafeG = 0, tubeMl = 0, maxFlowWhileHot = 0;
  bool lever = true, plugOnline, stuckOn = false, pumpWorks = true, carafe = true;
  bool valveStuck = false, basketHigh = false;
  Outputs out = {false, 0, Led::Off};

  Rig(Heat h, bool stepper = true)
      : r{h, stepper, 1500, 200, 45, 300, 95, 700, 600}, brew(r), plugOnline(h == Heat::Plug) {
    if (h == Heat::Hand) waterC = 99;
  }
  void tick(bool pressed = false) {
    bool on = out.heat || stuckOn;
    float watts = on && lever ? 1500 : 0;
    waterC += (watts * 0.9f - 60) * DT / (4.186f * fmaxf(kettleMl, 50));
    float want = valveStuck ? 600 : out.flowMlMin;
    if (pumpWorks) {
      float ml = fminf(want / 60 * DT, kettleMl);
      kettleMl -= ml;
      tubeMl += ml;
      float through = fmaxf(tubeMl - 20, 0);
      tubeMl -= through;
      carafeG += through;
    }
    if (watts > 0) maxFlowWhileHot = fmaxf(maxFlowWhileHot, out.flowMlMin);
    bool tank = r.heat == Heat::Tank;
    Inputs in = {pressed, tank ? NAN : waterC, carafe ? 700 + carafeG : 0.0f,
                 plugOnline, on, watts, basketHigh};
    out = brew.step(DT, in);
  }
  void until(State s, float limit = 3600) {
    for (float t = 0; t < limit && brew.state != s && brew.state != State::Fault; t += DT) tick();
  }
  void wait(float s) { for (float t = 0; t < s; t += DT) tick(); }
  bool faulted(const char *part) {
    until(State::Done);
    tick();
    CHECK(out.flowMlMin == 0 && !out.heat);
    bool ok = brew.state == State::Fault && strstr(brew.fault, part);
    if (!ok) printf("  got %s: %s\n", stateName(brew.state), brew.fault);
    return ok;
  }
};

int main() {
  // Every heat source with both kinds of mover brews a full pot.
  for (Heat h : {Heat::Plug, Heat::Hand, Heat::Tank})
    for (bool stepper : {true, false}) {
      Rig g(h, stepper);
      g.tick(true);
      g.until(State::Done);
      CHECK(g.brew.state == State::Done);
      CHECK(fabsf(g.carafeG - 1500) < 5);
      CHECK(g.maxFlowWhileHot == 0);
    }
  { Rig g(Heat::Hand); g.waterC = 20; g.tick(true); CHECK(g.faulted("too cold")); }
  { Rig g(Heat::Plug); g.lever = false; g.tick(true); g.wait(10);
    CHECK(g.out.led == Led::Slow); CHECK(g.faulted("too long")); }
  { Rig g(Heat::Plug); g.tick(true); g.wait(60); g.lever = false; CHECK(g.faulted("stopped early")); }
  { Rig g(Heat::Plug); g.stuckOn = true; g.tick(true); g.until(State::Done);
    CHECK(g.brew.state == State::Fault); CHECK(g.maxFlowWhileHot == 0); }
  { Rig g(Heat::Plug); g.tick(true); g.until(State::Pour); g.stuckOn = true; g.tick();
    CHECK(g.faulted("had power")); }
  { Rig g(Heat::Plug); g.tick(true); g.wait(60); g.plugOnline = false; CHECK(g.faulted("not answering")); }
  { Rig g(Heat::Plug); g.tick(true); g.until(State::Pour); g.plugOnline = false;
    g.until(State::Done); CHECK(g.brew.state == State::Done); }
  { Rig g(Heat::Tank); g.tick(true); g.until(State::Pour); g.kettleMl = 100; CHECK(g.faulted("stopped flowing")); }
  { Rig g(Heat::Tank); g.pumpWorks = false; g.tick(true); CHECK(g.faulted("no water")); }
  { Rig g(Heat::Tank); g.tick(true); g.until(State::Pour); g.carafe = false; CHECK(g.faulted("removed")); }
  { Rig g(Heat::Tank); g.carafeG = 400; g.tick(true); CHECK(g.faulted("not empty")); }
  { Rig g(Heat::Hand, false); g.tick(true); g.until(State::BloomWait); g.valveStuck = true;
    CHECK(g.faulted("will not stop")); }
  // A brief high-water warning pauses the pour; a long one gives up.
  { Rig g(Heat::Tank); g.tick(true); g.until(State::Pour); g.basketHigh = true; g.wait(30);
    CHECK(g.out.flowMlMin == 0 && g.brew.state == State::Pour);
    g.basketHigh = false; g.until(State::Done); CHECK(g.brew.state == State::Done); }
  { Rig g(Heat::Tank); g.tick(true); g.until(State::Pour); g.basketHigh = true; CHECK(g.faulted("not draining")); }
  { Rig g(Heat::Tank); g.tick(true); g.until(State::Pour); g.tick(true); CHECK(g.faulted("button"));
    g.tick(true); CHECK(g.brew.state == State::Idle); }

  CHECK(fabsf(pt100C(138.51f) - 100) < 0.05f);
  CHECK(fabsf(pt100C(119.40f) - 50) < 0.05f);
  bool on = false; float w = 0;
  CHECK(parsePlug("{\"id\":0, \"output\":true, \"apower\":1487.3, \"voltage\":120}", on, w) && on && fabsf(w - 1487.3f) < .1f);
  CHECK(parsePlug("{\"output\":false,\"apower\":0.0}", on, w) && !on);
  CHECK(!parsePlug("{\"code\":404}", on, w));

  printf(failures ? "%d checks failed\n" : "all checks passed\n", failures);
  return failures != 0;
}
