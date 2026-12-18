# Grand Slop Racing VI

[Русский](README.ru.md)

Windows driving mod with force feedback, independent USB wheel and pedal inputs, sequential and H-pattern shifting, and an analog handbrake. It adds fixed hood and dashboard cameras with adjustable position and field of view, plus a movable, resizable input display.

## Setup

1. Use **VODKA Launcher 0.7.7** with the [bundled integration patch](integration/vodka-0.7.7.patch). The mod targets build **1.0.2.1**. The patch adds the launcher settings, the in-game **Wheel** tab, and the camera integration.
2. Download the Windows ZIP from [Releases](https://github.com/artyom0241/Grand-Slop-Racing-VI/releases) or build the mod with `cargo build --locked --release -p port-vodka`. Copy the DLL from the ZIP or `target/release` into the launcher's `mods` folder. Keep its original filename. Turn on **Native mods**.
3. On the **Mods** page, click the gear next to the mod. Select **Assign** beside a control, then move the wheel, a pedal, the shifter, or the handbrake. The launcher detects the device and input.
4. In game, press **F10** and open **Wheel**. Use **Cameras** for the hood and dashboard views or **HUD & LEDs** for the input display, its size, and its position.

To build the integration, place the VODKA 0.7.7 checkout alongside the `Grand-Slop-Racing-VI` checkout. In the VODKA checkout, run `git apply ../Grand-Slop-Racing-VI/integration/vodka-0.7.7.patch`, then build the portable package with `.\scripts\build-release.ps1 -AllowDirty -SkipInstaller`.

The integration patch includes the Radeon startup fix for hardware ray tracing. To apply it to an existing VODKA 0.7.7 installation, copy the installed `shader-replace` directory, then replace the eight matching files in the copy with the files from `shader-overrides` in the release ZIP. In VODKA, select the copied directory under **Settings → Advanced → Shader replacements**.

## Recommended force feedback

These are the settings used with the MOZA R12 Base. When applying the [INI profile](dist/ffb-recommended.ini) manually, update the matching keys in the mod's existing INI to keep your bindings. Rack direction depends on the wheel base. Use the direction that produces self-centering in a steady turn. The rack model keeps its own protection against runaway torque even with the standard-mode guard off.

| Setting | Value |
| --- | --- |
| Force feedback | On |
| Feel preset | Sport |
| Overall gain | 65% |
| Steering weight | 100% |
| Rack torque | On |
| Reverse rack torque | On (MOZA R12 Base) |
| Fade-in, standard guard, automatic steering follow | Off |
| Spring, damper, soft clip | 0 |
| Rumble | 60% |
| Tyre feel | 60% |
| Road feel | 1.2 |
| Surface feel | 60% |
| Weather feel | 70% |
| Engine feel | 30% |
| Damage feel | 75% |
| Air feel | 70% |
| Impact strength | 0.8 |

**Steering weight** adds turning resistance. It is strongest while parked, higher with the engine off, and eases as the vehicle rolls. Set it to **0%** to turn off the additional resistance.

## Tested hardware

| Control | Device |
| --- | --- |
| Wheel base | MOZA R12 Base |
| Accelerator, brake, and clutch | SIMSONN Plus X |
| Sequential shifter | SIMAKER Shifter |
| Analog handbrake | SIMAKER-Handbrake |
