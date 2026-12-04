---
name: web-design-engineering
description: Design, build or review interaction and motion on LangSpan's marketing website and web demos. Use when asked to improve the website, a landing page, a web demo or recording page, its animations, mobile behavior, accessibility or performance.
---

# Web design engineering

Motion on the website follows how often the user meets it, responds at
once, and stays legible with motion reduced. Check it on real devices, not
only on a fast laptop.

## Load

From the [catalog](../../../docs/engineering/catalog.md): DES-001 to DES-020,
UX-001 to UX-008, TUI-006 Authentic demonstrations and STO-001. The
[interaction design](../../../docs/engineering-standard.md#interaction-design)
section holds the web defaults: curve, durations and scales. Load
`product-storytelling` for any page that tells the product's story, and the
website repository's own instructions and checks.

## Protect first

- Recordings show the real product, labeled Recorded, Simulated or
  Illustration, within [the positioning](../../../docs/positioning.md).
- Never disable zoom or ignore `prefers-reduced-motion`.

## Method

1. **Read the existing design system** and the website repository's checks
   before changing anything.
2. **Match motion to frequency.** Frequent controls don't animate; occasional
   ones use the defaults; a rare moment may take longer, with a reason.
3. **Apply the defaults:** the fast-start curve, no ease-in, named properties
   instead of `transition: all`, popovers that grow from their trigger near
   scale 0.95, a press near scale 0.97.
4. **Make it work on touch:** hover only behind `(hover: hover) and (pointer:
   fine)`, inputs at 16 px or more, numbers in `tabular-nums` where they
   change.
5. **Break it** with long text, empty and single items, a narrow phone,
   reduced motion and input during an animation. For a draggable sheet, try
   a slow drag, a quick flick and a grab while it closes, on a real phone
   (DES-015).
6. **Compare prototypes** for a real design question, and record the choice.
7. **Review the rendered page** as before, after and why, on a phone and a
   desktop.

## Tools

- The website repository's own review scripts and browser checks.
- A browser's device emulation and a real phone; the browser's performance
  panel for frame and input timing.
- The reduced-motion setting of the operating system.
- The [feature map](../../../docs/feature-map.md): each feature's shared name,
  where a user meets it, and the command or browser check that shows it
  working.

For a live comparison, use the [worked interaction review](references/comparing-interactions.md).
For anything that plays on its own, write the brief, the clock and the
checks from [motion that can be checked](references/motion.md).

## Examples

- Good: the menu took 400 ms with ease-in. At 180 ms with the fast-start
  curve it feels immediate, and with reduced motion it fades.
- Bad: a scroll-triggered animation on every section that delays the text.

## Evidence and acceptance

- Phone and desktop captures, reduced motion on and off.
- Frame and input timing on a mid-range phone.
- The website repository's checks passing.

## Continue, stop or escalate

- Escalate a change of brand, copy claims or recorded evidence to the owner.

## Failure modes

- Tuning on the developer's machine only.
- Decorative motion that delays content.
- An unlabeled simulation.
