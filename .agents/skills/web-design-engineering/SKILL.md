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
UX-001 to UX-004, UX-006 to UX-008, TUI-006 Authentic demonstrations and STO-001.

## Protect first

- Never disable zoom or ignore prefers-reduced-motion.
- Recordings show the real product, labeled Recorded, Simulated or
  Illustration, within [the positioning](../../../docs/positioning.md).

## Method

1. **Read the existing design system** and the website repository's checks
   before changing anything.
2. **Match motion to frequency.** Frequent controls don't animate; occasional
   ones use the defaults; a rare moment may take longer, with a reason.
3. **Make it work on touch:** hover only behind `(hover: hover) and (pointer:
   fine)`, inputs at 16 px or more, numbers in `tabular-nums` where they
   change.
4. **Break it** with long text, empty and single items, a narrow phone,
   reduced motion and input during an animation. For a draggable sheet, try
   a slow drag, a quick flick and a grab while it closes, on a real phone
   (DES-015).
5. **Compare prototypes** for a real design question, and record the choice.
6. **Review the rendered page** as before, after and why, on a phone and a
   desktop.

## Tools

- The website repository's own review scripts and browser checks.
- A browser's device emulation and a real phone; the browser's performance
  panel for frame and input timing.
- The reduced-motion setting of the operating system.
- The [feature map](../../../docs/feature-map.md).

For anything that plays on its own, write the brief, the clock and the
checks from [motion that can be checked](references/motion.md).

## Examples

- Bad: a scroll-triggered animation on every section that delays the text.

## Evidence and acceptance

- Phone and desktop captures, reduced motion on and off.
- Frame and input timing on a mid-range phone.
- The website repository's checks passing.

## Continue, stop or escalate

- Escalate a change of brand, copy claims or recorded evidence to the owner.

## Failure modes

- Decorative motion that delays content.
- An unlabeled simulation.
