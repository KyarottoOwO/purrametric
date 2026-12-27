# For coding agents

Read [CONTRIBUTING.md](CONTRIBUTING.md) first. It has the layout, the commands and the rules for the
audio thread.

- Names carry the meaning. A comment says only what the code can't: why, a safety rule, where a
  number comes from. Every `unsafe` block says why it is sound.
- Commits: `<area>: <Imperative summary>`, for example `crates/dsp: Start streams at their settings`.
- Text in the app is short and plain, and says what to do next.
- Never attach to, restart or play into a device somebody is using. Test with an idle virtual cable.
- Change the version constants in `crates/link` when the meaning of shared memory or of the settings
  file changes: after an update, Windows may go on with the old DLL for a while.
