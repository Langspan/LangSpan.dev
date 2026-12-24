use release_smoke::report::{Status, Step, render};

#[test]
fn a_step_is_one_line_of_five_fields_whatever_its_detail_holds() {
    let step = Step {
        suite: "packaged".into(),
        step: "doctor".into(),
        status: Status::Fail,
        millis: 7,
        detail: "one\ttwo\nthree".into(),
    };
    assert_eq!(
        render(&[step]),
        "packaged\tdoctor\tfail\t7\tone two three\n"
    );
}
