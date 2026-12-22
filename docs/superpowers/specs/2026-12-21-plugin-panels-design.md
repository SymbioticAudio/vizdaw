# Panels for the built-in plug-ins (design, 2026-12-21)

The owner asked for the visual panels the suite spec (§12) had put in 27.3, and approved the mockups on 2026-12-21
on one condition: **every panel takes its look from the theme the user picked.**

## What each window shows

Under the existing header, a built-in's window shows its panel. A **Panel | List** switch in the header goes back to
the parameter list. The choice is one app preference (`pluginPanels`, on by default), also the command
`plugins.show_panels`.

| Unit | Picture | Drag on the picture |
|---|---|---|
| Channel EQ | the summed response, the chosen band filled | each band: frequency and gain; each filter: frequency |
| Compressor | output against input, gain-reduction meter | threshold |
| Limiter | output against input, gain-reduction meter | ceiling |
| Gate | output against input, hysteresis band, meter | threshold |
| Reverb | decay to −60 dB, and the decay at 8 kHz | decay |
| Delay | the echoes, left up and right down; division grid | — |
| Modulation | the sweep of each side | — |
| Saturator | the curve; a sine before and after | — |
| Utility | width and balance | balance |

Every parameter has a control on the panel. A control that does nothing at the current settings is dimmed.

## Rules

- **Theme.** Colours, corners, label case, legend face, knobs and readouts come from `appearance::current()` at each
  draw. No colour is written in the panel code. A theme change shows at once.
- **Curves are the DSP's own.** `core_dsp::curves` calls the units' coefficient, gain-computer and shaper functions.
- **Editing** uses the parameter gestures the list uses: a drag is one undo step, also when it moves two parameters.
  A double-click sets the default. Arrow keys step a focused knob (Shift: ten times).
- **Values** are read on the windows' tick while a built-in's window is open: a setting reaches the plug-in at its next
  audio block, after the read its change caused, and gain reduction moves with no change at all.
- **Accessibility.** Knobs and handles are `slider`s with the parameter's name and text; switches are `checkbox`es and choices `radio`s in a `radiogroup`.
- **Co-Producer** needs nothing new: every parameter is already set by `mixer.set_param`.

## Not here

A live spectrum behind the EQ curve (it needs an analyser tap in the engine). Resizable panels.
