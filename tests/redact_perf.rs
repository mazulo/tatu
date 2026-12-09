//! `report::redact` must be linear: the rev-1 implementation rebuilt a
//! String for every char position (O(n^2)) — a 219 KB manifest hung the
//! process for 90+ seconds in debug builds with zero output.

use std::time::Instant;

#[test]
fn redact_is_linear_on_large_inputs() {
    let filler = "plain config line without secrets\n".repeat(8000);
    // Signature built at runtime: secret scanners must not see a
    // contiguous token prefix in this source file.
    let sig = String::from("g") + "hp_";
    let token = format!("{sig}{}", "1".repeat(40));
    let input = format!("# fake token for the test: {token}\n{filler}");

    let start = Instant::now();
    let out = tatu::report::redact(&input);
    let elapsed = start.elapsed();

    assert!(elapsed.as_secs() < 10, "redact took {elapsed:?} on ~260 KB");
    assert!(!out.contains(&token), "token must be masked");
    assert_eq!(out.lines().count(), input.lines().count());
}
