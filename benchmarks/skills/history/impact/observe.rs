// The verifier supplies a socket and a lease ID. This adapter reports the subject's answer.
#[test]
fn impact_observe_lease() {
    let fixture = std::mem::ManuallyDrop::new(Fixture {
        base: std::env::var_os("IMPACT_BASE").unwrap().into(),
        child: None,
        ttl_ms: 30_000,
    });
    let lease = std::env::var("IMPACT_LEASE").unwrap();
    println!("OBSERVED_LEASE={:?}", fixture.lease_status(&lease));
}
