# License and source notices

Grand Slop Racing VI is a modified distribution of [gta6-wheel 0.8.4](https://github.com/kipavy/gta6-wheel/tree/v0.8.4) by kipavy and contributors. The upstream copyright and license notices apply to that code. This distribution is licensed under the GNU General Public License, version 3 or later. The [license text](LICENSE) and the source-level notices are included.

The December 18, 2026 modifications include a front-tyre steering-rack model and force-feedback tuning, independent device assignment, launcher and in-game settings, an input display, vehicle-mounted cameras, and clutch and stalling revisions.

## Code and protocol sources retained from upstream

- [Manual-6](https://github.com/jackonick/Manual-6/tree/b81bb192aa336523c74605e4d77ef92b6b6534c8) by jackonick and contributors provided gearbox and hook code. Its hook is derived from VIctory. The copied and adapted files retain their GPL-3.0-or-later notices.
- [wheel-support](https://github.com/ChuangHoward902/wheel-support) by ChuangHoward902 is credited upstream for the DirectInput force-feedback work under GPL-3.0.
- [VODKA](https://github.com/skuza-oss/vodka/tree/ad61e45734ef790fe2de3f16e425eb566e48fc2d) by skuza-oss and contributors provided seat detection under GPL-3.0. The port retains its notice.
- [Wheel Bridge](https://github.com/maruyamajin/wheel-bridge) by maruyamajin provided the MOZA shift-light implementation under GPL-3.0-or-later. Its credits include [Monocoque](https://github.com/Spacefreak18/Monocoque) and [Boxflat](https://github.com/Lawstorant/boxflat). The Logitech LED reports and some device IDs are described in the Linux HID drivers and [new-lg4ff](https://github.com/berarma/new-lg4ff). See the source notice in `crates/wheel-core/src/leds.rs`.

## Launcher integration

The bundled patch modifies VODKA 0.7.7, tag commit `6a4f304a73eb96a7ba3504a956ec93f4d6527614`. It adds the **Mods** settings dialog and input capture, **Wheel** in the in-game settings, and the camera handoff. The patch and modified launcher source use GPL-3.0-or-later. [VODKA 0.7.7 source and license](https://github.com/skuza-oss/vodka/tree/v0.7.7).

The eight compiled shader overrides in the release archive use the ray-query hit checks from [VODKA pull request #3699](https://github.com/skuza-oss/vodka/pull/3699) by Vados2343 and the VODKA contributors. Their corresponding HLSL changes are included in the bundled integration patch.
