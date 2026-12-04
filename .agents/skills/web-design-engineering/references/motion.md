# Motion that can be checked

Adapted from the website's motion playbook and its `langspan-motion`
standard (REPO-004). Use the [engineering standard's interaction rules](../../../../docs/engineering-standard.md#interaction-design)
for curves and durations on both the website and the dashboard. Use the
website playbook for other site-specific numbers. This reference guides the dashboard's Live view
(`src/dashboard-live-view.js`), its demo page and any recording page in this
repository. Unverified until measured under the
[#1156](https://github.com/Langspan/LangSpan.dev/issues/1156) protocol.

## Write the brief in numbers

- Replace every adjective with a value. "Smooth" becomes a curve and a
  duration; "subtle" becomes opacity 0 to 1 and 8 px of travel. An adjective
  left in the brief becomes the model's default.
- Name the defaults you don't want, because they stay until named: glow,
  gradients, particles, camera drift or zoom, a fake cursor or typing, and
  labels the brief didn't ask for. Say what to remove as well as what to add.
- Give a spring its damping ratio, not a feel. A state change settles with no
  overshoot (damping 1.0).

## Write the clock first

- One timing source drives the picture, the captions and any film of it.
  The Live view's `PACING` in `src/dashboard-live.js` is a copy of the
  hero's `pacing.json`. `tests/live-view-model.test.mjs` compares it with
  `fixtures/live-view-hero.json`, not with the site, so change the site's
  file, the fixture and the copy together.
- Expose one `renderAt(t)` that draws any frame from `t` alone, as the Live
  view does. Write each position, opacity and color as a closed-form
  function of `t`. State carried from frame to frame breaks seeking and makes
  captures differ from playback.
- Seeking pauses playback, and the same `t` draws the same pixels whether
  reached by playing or by jumping.

## Check the motion, not stills

A review of screenshots passes an animation that never moves.

- **Seek parity.** Seek to four times, away and back, and compare the
  frames.
- **Freezes.** For a recording, run a freeze detector on the decoded file.
  A hold that the timing doesn't declare is a bug. A 150 ms change to one
  word sits below a detector's noise floor; check that it changes the
  decoded pixels instead.
- **Times from a tool.** Read times and durations from the decoder, the seek
  function or the timing source, never from a number a model typed.
- **Loops** render frames 0 to N − 1, never frame N, which repeats frame 0
  and stutters at the seam.
- **A person presses play** on a phone and a desktop before anything that
  moves ships.

## Frame for the phone

- Judge at 390 and 320 px as well as desktop. A wide scene shrunk to a phone
  isn't a phone layout; compose one.
- Set a minimum text size in pixels and measure it. Keep text wholly in
  frame or wholly out, and never crop a provenance label.
- Give each moving actor its own lane, and put moving objects behind text,
  never across it.

## Deliver it

- Animate only under `prefers-reduced-motion: no-preference`, and listen for
  the setting to change. With motion reduced, nothing plays on its own and
  the still state is complete. `?motion=static` forces the same state.
- Content that moves on its own for more than 5 seconds beside other content
  has a visible pause (WCAG 2.2.2). Starting on scroll counts as on its own.
- Films ship as WebM then MP4, `muted playsinline`, with a poster and
  `preload="none"`, loaded when their panel opens. No GIFs on a page. Images
  below the first screen have a width, a height and `loading="lazy"`; the
  largest first-screen element is never lazy.

## Curves

The owner decided on 4 December 2026 to follow Emil Kowalski's
recommendations (SRC-001), as the
[engineering standard](../../../../docs/engineering-standard.md#interaction-design)
states them:

- One curve, `cubic-bezier(0.23, 1, 0.32, 1)`, for entering and exiting.
  Never ease-in.
- Interface motion stays under 300 ms. Modals, drawers and sheets may take
  up to 500 ms.
- An exit is shorter and simpler than its entrance, about 150–200 ms against
  200–280 ms, and leaves the way it came.

The dashboard follows this: `--action-ease` in `src/dashboard.html` and the
Live view's curves in `PACING`. The website's standard still uses
`cubic-bezier(0.16, 1, 0.3, 1)` for entrances and the ease-in
`cubic-bezier(0.7, 0, 0.84, 0)` for exits, so its `pacing.json` and
`langspan-motion` standard need the same change; until they make it, the
Live view's `PACING` and `fixtures/live-view-hero.json` differ from the
site's file in these curves alone.
