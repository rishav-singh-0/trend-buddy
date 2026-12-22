use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn calendar_binary_emits_the_decision_and_rejects_invalid_input() {
    let evaluate = |input: &[u8]| {
        let mut worker = Command::new(env!("CARGO_BIN_EXE_turn-of-the-month"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        worker.stdin.take().unwrap().write_all(input).unwrap();
        worker.wait_with_output().unwrap()
    };

    let output = evaluate(
        br#"{
            "today": 1,
            "calendar": [
                {"date":"2026-05-29","ordinal":1,"shortened":false},
                {"date":"2026-06-02","ordinal":2,"shortened":false},
                {"date":"2026-06-03","ordinal":3,"shortened":false},
                {"date":"2026-06-04","ordinal":4,"shortened":false},
                {"date":"2026-06-05","ordinal":5,"shortened":false}
            ],
            "opening": {"price":100,"available_cash":1050,"turnover":1000000,
                        "fee_reserve":51,"tradable":true}
        }"#,
    );
    assert!(output.status.success());
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["action"], "enter");
    assert_eq!(result["trades"][0]["legs"][0]["quantity"], 9);
    assert_eq!(
        result["trades"][0]["exit_at"],
        serde_json::json!({"at":"date_open","value":"2026-06-05"})
    );

    let invalid = evaluate(b"{}");
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
}
