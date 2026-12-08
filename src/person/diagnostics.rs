/// The `--json` form of `findings`, which `langspan_doctor` returns too.
pub(crate) fn findings_json(findings: &[(bool, String)]) -> serde_json::Value {
    let problems = findings.iter().filter(|(ok, _)| !ok).count();
    let items: Vec<serde_json::Value> = findings
        .iter()
        .map(|(ok, text)| serde_json::json!({"ok": ok, "detail": text}))
        .collect();
    serde_json::json!({"problems": problems, "findings": items})
}
