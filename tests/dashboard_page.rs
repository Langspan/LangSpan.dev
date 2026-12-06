//! The dashboard page's shell (issue #668) and its design floor (issue
//! #659), checked as text in the page's sources: no browser runs in the
//! suite, and `scripts/dashboard-browser-check.mjs` checks the same page
//! drawn. In-process only: no daemon, socket or process.

const SHELL: &str = include_str!("../src/dashboard/dashboard.html");
const LIVE_CSS: &str = include_str!("../src/dashboard/dashboard-live-view.css");
const VALUE_CSS: &str = include_str!("../src/dashboard/dashboard-value.css");
const MOMENTS_CSS: &str = include_str!("../src/dashboard/dashboard-moments.css");
const VALUE_VIEW: &str = include_str!("../src/dashboard/dashboard-value-view.js");

/// The page's one style block, with the Live and Value views' rules where
/// the page includes them.
fn style() -> String {
    let start = SHELL.find("<style>").unwrap() + "<style>".len();
    let end = SHELL.find("</style>").unwrap();
    SHELL[start..end]
        .replace("/*langspan:live-view-css*/", LIVE_CSS)
        .replace("/*langspan:value-view-css*/", VALUE_CSS)
        .replace("/*langspan:moments-view-css*/", MOMENTS_CSS)
}

fn without_comments(css: &str) -> String {
    let mut out = String::new();
    let mut rest = css;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        rest = rest[at..].split_once("*/").map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

const LIGHT: &str = ":root";
const DARK: &str = "[data-theme=\"dark\"]";

/// The style's top-level blocks, as (selector, body) pairs.
fn blocks(css: &str) -> Vec<(String, String)> {
    let css = without_comments(css);
    let (mut out, mut selector, mut body, mut depth) =
        (Vec::new(), String::new(), String::new(), 0);
    for c in css.chars() {
        match (c, depth) {
            ('{', 0) => depth = 1,
            ('}', 1) => {
                out.push((selector.trim().to_owned(), std::mem::take(&mut body)));
                selector.clear();
                depth = 0;
            }
            (_, 0) => selector.push(c),
            _ => {
                depth += usize::from(c == '{');
                depth -= usize::from(c == '}');
                body.push(c);
            }
        }
    }
    out
}

/// The rules outside the token blocks, as `selector{body}` text.
fn past_tokens(css: &str) -> String {
    blocks(css)
        .into_iter()
        .filter(|(selector, _)| selector != LIGHT && selector != DARK)
        .map(|(selector, body)| format!("{selector}{{{body}}}"))
        .collect()
}

/// The bodies of every token block with this selector.
fn tokens(css: &str, selector: &str) -> String {
    blocks(css)
        .into_iter()
        .filter(|(s, _)| s == selector)
        .map(|(_, body)| body + ";")
        .collect()
}

/// Hex, `rgb()` and `hsl()` colours in `css`.
fn colour_literals(css: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in css.match_indices('#') {
        let hex: String = css[at + 1..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        if [3, 4, 6, 8].contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            found.push(format!("#{hex}"));
        }
    }
    for function in ["rgb(", "rgba(", "hsl(", "hsla("] {
        found.extend(
            css.match_indices(function)
                .map(|(at, _)| css[at..].chars().take(24).collect::<String>()),
        );
    }
    found
}

#[test]
fn colours_and_fonts_go_through_tokens_with_a_dark_value() {
    let style = style();
    let rules = past_tokens(&style);
    assert!(
        rules.contains(".live .pop{"),
        "the Live view's rules are checked too"
    );
    assert!(
        rules.contains(".vv-plot .grid{"),
        "the Value view's rules are checked too"
    );
    for declaration in rules.split([';', '{', '}']) {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let (property, value) = (property.trim(), value.trim());
        assert_eq!(
            colour_literals(value),
            Vec::<String>::new(),
            "{declaration}"
        );
        if property == "font-family" || property == "font" {
            assert!(
                value == "inherit"
                    || value.ends_with("var(--mono)")
                    || value.ends_with("var(--sans)"),
                "a font past the token blocks: {declaration}"
            );
        }
    }
    // Each colour token the light theme declares has a dark value, except
    // the site's palette, which the themed tokens name.
    let palette = [
        "--paper",
        "--ink",
        "--slate",
        "--coral",
        "--coral-ink",
        "--muted",
        "--line",
        "--white",
    ];
    let dark = tokens(&style, DARK);
    for declaration in tokens(&style, LIGHT).split(';') {
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if !colour_literals(value).is_empty() && !palette.contains(&name) {
            assert!(
                dark.contains(&format!("{name}:")),
                "{name} has no dark value"
            );
        }
    }
}

#[test]
fn the_page_meets_the_floor_for_labels_heads_and_states() {
    let style = style();
    assert!(!SHELL.contains("eyebrow"), "an eyebrow above the heading");
    for rule in [
        "text-wrap: balance",
        ".button:active",
        ".button:disabled",
        "html, body { overflow-x: clip; }",
    ] {
        assert!(style.contains(rule), "missing: {rule}");
    }
    // Labels and chips use the body face; paths in a table cell or code keep
    // the monospace.
    let rules = past_tokens(&style);
    for selector in [".chip{", ".live .wire-label-message{"] {
        let at = rules
            .find(selector)
            .unwrap_or_else(|| panic!("no rule {selector}"));
        let body = &rules[at..at + rules[at..].find('}').unwrap()];
        assert!(!body.contains("var(--mono)"), "a mono label: {body}");
    }
    // A popover is set apart by its border, without a shadow under it.
    let at = rules.find(".live .pop{").unwrap();
    assert!(!rules[at..at + rules[at..].find('}').unwrap()].contains("box-shadow"));
}

/// The Value view (issue #658, ADR 0045): outcomes first, each data region
/// a skeleton until its figures arrive, and a renderer that places every
/// value as text and asks this origin's `/api/value` and nothing else.
#[test]
fn the_value_view_is_ordered_outcomes_first_and_places_values_as_text() {
    let start = SHELL.find("<section id=\"value-view\"").unwrap();
    let markup = &SHELL[start..SHELL.find("<!-- The Files panels").unwrap()];
    // The owner's order (issue #743): value delivered leads.
    let order = [
        "<h2 id=\"value-heading\">Value delivery</h2>",
        "<h2 id=\"value-val\">Value delivered</h2>",
        "<h2 id=\"value-dora\">Delivery performance</h2>",
        "<h2 id=\"value-mix\">Work mix</h2>",
        "<h2 id=\"value-backlog\">Backlog</h2>",
        "<h2 id=\"value-work\">Coordination</h2>",
        "What LangSpan did between agents, last 24 hours",
        "How these are measured",
        "id=\"value-sheet\"",
    ];
    let at: Vec<usize> = order
        .iter()
        .map(|part| markup.find(part).unwrap_or_else(|| panic!("no {part}")))
        .collect();
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{at:?}");
    for region in ["val", "dora", "mix", "backlog", "work"] {
        let (_, after) = markup
            .split_once(&format!("data-region=\"{region}\">"))
            .unwrap_or_else(|| panic!("no {region} region"));
        assert!(
            after
                .trim_start()
                .starts_with("<div class=\"vv-skeleton\">"),
            "{region} does not start as a skeleton"
        );
        assert!(
            VALUE_VIEW.contains(&format!("{region}: value")),
            "{region} is drawn"
        );
    }
    assert!(!markup.contains("data-region=\"strip\"") && !markup.contains("id=\"value-cost\""));
    // The policy allows no style attribute, and the claims table is gone.
    assert!(!markup.contains(" style=") && !markup.contains("vv-claims"));
    // No controlled-test panel, and no icon in a section title or source tag
    // (stat cards are drawn without one, and the browser check reads them).
    assert!(!markup.contains("value-test") && !markup.contains("Controlled test"));
    assert!(!markup.contains("data-value-icon") && !VALUE_VIEW.contains("valueIcon"));
    for markup_sink in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
    ] {
        assert!(!VALUE_VIEW.contains(markup_sink), "{markup_sink}");
    }
    assert_eq!(VALUE_VIEW.matches("fetch(").count(), 1);
    assert!(VALUE_VIEW.contains("fetch('/api/value', { headers: { 'X-LangSpan-Token': token }"));
    // The design floor: the stamp leads the styles, and nothing animates.
    assert!(VALUE_CSS.starts_with("/* Hallmark · v2.0.0 · shape: app screen"));
    assert!(!VALUE_CSS.contains("transition") && !VALUE_CSS.contains("animation"));
}

#[test]
fn the_views_are_live_and_value_with_problems_under_the_canvas() {
    let markup = &SHELL[SHELL.find("<body>").unwrap()..SHELL.find("<script>").unwrap()];
    assert!(!markup.contains("id=\"view-files\""), "a Files tab");
    assert!(markup.contains("id=\"view-live\""));
    assert!(markup.contains("id=\"view-value\""));
    assert!(!markup.contains("The Value view arrives with /api/value"));
    // The owner's design pass (issue #730): no subtitle, no workspace and
    // branch list, no footer and no Coordinator health.
    for gone in [
        "id=\"context\"",
        "id=\"live-repo\"",
        "id=\"live-branch\"",
        "data-status-agents",
        "<footer",
        "Coordinator health",
        "id=\"health-more\"",
    ] {
        assert!(!markup.contains(gone), "{gone}");
    }
    assert!(markup.contains("<span id=\"live-agents\">0 agents active</span>"));
    // The owner restored Pause on 4 December 2026 (WCAG 2.2.2): the view
    // moves on its own, so a visible control stops it.
    assert!(markup.contains(
        "<button type=\"button\" class=\"live-pause\" aria-label=\"Pause the view\" data-hero-play>Pause</button>"
    ));
    assert!(markup.contains(
        "<p class=\"live-status\"><span data-status-held>0 writes</span> held in the last 10 min</p>"
    ));
    // + and − are drawn, not typed, so they sit centered.
    for zoom in ["data-cam=\"in\"><svg", "data-cam=\"out\"><svg"] {
        assert!(markup.contains(zoom), "{zoom}");
    }
    // What is not coordinated is a section of its own, hidden until there
    // is a problem, after the canvas and outside the Files panels the demo
    // shows.
    let problems = markup
        .find("<section class=\"panel uncoordinated\" id=\"uncoordinated\"")
        .expect("a section for what is not coordinated");
    let tag = &markup[problems..problems + markup[problems..].find('>').unwrap()];
    assert!(tag.ends_with(" hidden"), "{tag}");
    assert!(markup.find("id=\"live-view\"").unwrap() < problems);
    let files = markup.find("<div id=\"files-view\" hidden>").unwrap();
    let between = &markup[files..problems];
    assert_eq!(
        between.matches("<div").count(),
        between.matches("</div>").count(),
        "the section is inside the Files panels"
    );
    let script = &SHELL[SHELL.find("<script>").unwrap()..];
    // An old link to the Files view lands on Live.
    assert!(script.contains("files: 'live'"));
}

#[test]
fn the_page_links_installable_manifest_icons_and_token_prompt_without_credentials() {
    let head = &SHELL[..SHELL.find("<style>").unwrap()];
    for expected in [
        r##"<meta name="theme-color" content="#f4f3ef" media="(prefers-color-scheme: light)">"##,
        r##"<meta name="theme-color" content="#151513" media="(prefers-color-scheme: dark)">"##,
        r#"<meta name="apple-mobile-web-app-capable" content="yes">"#,
        r#"<link rel="manifest" href="/manifest.webmanifest">"#,
        r#"<link rel="icon" type="image/svg+xml" href="/icon.svg">"#,
        r#"<link rel="icon" type="image/png" sizes="512x512" href="/icon-512.png">"#,
        r#"<link rel="apple-touch-icon" sizes="512x512" href="/apple-touch-icon.png">"#,
    ] {
        assert!(head.contains(expected), "head missing {expected}");
    }
    assert!(!head.contains("?t="), "head must never carry a query token");
    assert!(SHELL.contains(r#"id="token-prompt""#));
    assert!(SHELL.contains(r#"<label for="token-input">Access token</label>"#));
    assert!(SHELL.contains(r#"id="token-save""#));
    assert!(!SHELL.contains("<form"), "CSP sets form-action 'none'");
}
