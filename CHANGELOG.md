# Changelog

## 0.1.0

The first release: noise suppression, an equalizer and VST plugins for any microphone, speaker or
headphones, for everything on your PC at once.

**What it does**
- **Noise suppression** comes first, so the equalizer and the plugins don't make the noise louder.
  Choose how strong it is.
- The **equalizer** has a curve you drag with the mouse, and a view with sliders. It shows the sound
  before and after while you change it.
- **VST3 and VST2 plugins** run in a program of their own. A plugin that crashes doesn't take your
  sound or Purrametric with it.
- **Presets** are built in, and you can save your own. Files from Equalizer APO, Peace, AutoEq and
  REW can be imported.
- A click on the icon next to the clock opens a small window with your devices and presets.

**Microphones**
- Other programs get the processed sound from your normal microphone. You don't have to choose
  another one in them.
- If you want a separate **virtual microphone**, Purrametric plays into a virtual cable such as the
  free VB-CABLE, which you install yourself.

**Installing and updating**
- There is an installer for normal PCs (x64) and one for PCs with an Arm processor. Both need
  Windows 10 version 2004 or newer.
- Purrametric looks for a newer version twice a day and shows an **Update** button with what changed.
  Nothing is installed until you press it, and you can turn the check off in the settings.
- Uninstalling puts your devices back as they were, and asks whether to keep your presets.
- **Equalizer APO** steps aside on the devices you turn on, so the sound isn't changed twice, and
  comes back when you remove them.

**Know first**
- The installer isn't signed yet, so Windows warns about it. Smart App Control, which some
  Windows 11 PCs have on, blocks it.
- Most plugins are made for x64 and don't load on PCs with an Arm processor.
- Plugins and the virtual microphone need Purrametric running. The equalizer and the noise
  suppression work without it.
- It is new and has been tried on few PCs. If a device doesn't work, please open an issue.
