# Device setup and recovery history

These notes record this project's installation, not a universal flashing recipe. Upstream instructions and packages may change. Use the guide for the exact board and keep original backups.

## Hardware and USB

The tested device is the original 2018 Echo Dot 3rd generation, D9N29T, codename `donut`, Fire OS family `donut_puffin`. Other board variants need their own instructions.

The six-pad USB area is described in [Brian Dorey's teardown](https://www.briandorey.com/post/echo-dot-3rd-gen-digging-deeper). On the **base PCB**, TM3 is ground (USB black), TM4 D-minus (white), and TM5 D-plus (green). The USB red +5 V lead was left unconnected and insulated; the Dot used its original barrel power supply. The nearby TM51 carries 12 V and must not connect to USB. These pad labels refer to the base PCB: matching labels on another board are not sufficient identification. Verify cable conductors rather than trusting colors alone.

Downloaded teardown photographs are retained only as ignored local reference material, with credit to the original page. They are not distributed in this repository.

## Unlock and backups

The user followed the [D9N29T unlock/root/TWRP guide](https://xdaforums.com/t/unlock-root-twrp-unbrick-amazon-echo-dot-3rd-gen-2018-donut.4801400/) with the v1.1.0 kit, running `bootrom-step.sh` and `fastboot-step.sh` on Linux. TWRP was reached. No unlock kit or vendor firmware is redistributed here.

The supplied `boot-recovery.sh` helper successfully returned this device to TWRP: run it on the installation laptop, then power-cycle the USB-connected Dot without pressing buttons. It reported a preloader handshake and `sending FACTORYM`. This message is part of entering recovery, not confirmation that TECHO5 is running. In ADB, use `wait-for-recovery` for recovery state; `wait-for-device` can wait indefinitely there.

Boot-critical partitions and both system slots were backed up and verified before installation. Early interrupted/partial copies were marked untrusted. Compressing the system image on the Dot before transferring it avoided the disconnect problem encountered during large raw transfers. Keep verified backups and their manifests separate from incomplete files.

## Installed software

The original system slots contained different Fire OS revisions. After verified backups, cache/data were wiped and Fire OS **6574.1 NS65741/8138** was installed into both slots through TWRP, rebooting recovery between installs as required by the slot-switching process.

The vendor package used was `update-kindle-donut_puffin-NS65741_user_8138_0013222529668.bin`; recorded SHA-256: `ac22b78cf94c2ebacfa90447b770b803d9f72f35858d5218975d97fea95a0245`.

[TECHO5 Dot](https://github.com/HuskerMinion/techo5-dot) release **dot-v1.0.102**, upstream commit prefix `c57846e`, was then installed using `tools/install-dot.py` from root TWRP after a dry run, with saved private Wi-Fi settings and device name Echo Lab. Installer health checks passed. `boot-root.zip` was not needed or flashed.

On this Dot, TECHO5 places Linux boot in **swdl**, with its filesystem in userdata, retaining the stock kernel/drivers and a TWRP copy. Do not assume an ordinary Android recovery partition layout. Upstream `to-twrp` restores recovery; the recorded return-to-Linux helper is `/data/techo5-store/techo5/back-to-linux.sh`. Check upstream documentation and installed state before recovery operations.

The native encrypted ESPHome API listens on TCP 6053. USB Linux console is `/dev/ttyACM0` at 115200 baud on the installation laptop. Device runtime logs were at `/data/techo5-linux/echod.log` and were also accessible through native API log subscription.

## Installation laptop

The laptop ran Ubuntu 24.10 Oracular. Broken APT mirrors were fixed by backing up Ubuntu source configuration and changing its Ubuntu archive URIs to `https://old-releases.ubuntu.com/ubuntu/`; third-party CUDA/NVIDIA sources were retained. This records the fix applied to that EOL installation, not a recommendation for a new Linux setup.

Installed tools included Python, Git, ADB, fastboot, libusb, Python USB/serial support, venv/pip and device rules. The user was added to `dialout`, and ModemManager was stopped for USB work. Setup scripts, verified backups, TECHO5 checkout and private Wi-Fi files remain under the laptop's `~/echo-dot-setup/`. The actual installation's paths are in the ignored local handoff.

The receiver currently runs independently on Windows; the laptop is only needed for USB maintenance and access to its private recovery artifacts.
