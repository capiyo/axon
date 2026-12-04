/// Shared guard for every live MongoDB test in this crate.
///
/// Without a URI, local runs explicitly report the test as skipped. CI sets
/// FUTURE_REQUIRE_LIVE_MONGODB=1 so a missing URI becomes a hard failure.
pub fn mongo_uri(test_name: &str) -> Option<String> {
    let required = std::env::var("FUTURE_REQUIRE_LIVE_MONGODB")
        .map(|value| value.trim() == "1")
        .unwrap_or(false);

    match std::env::var("FUTURE_TEST_MONGODB_URI") {
        Ok(uri) if !uri.trim().is_empty() => {
            eprintln!("RUNNING live MongoDB test: {test_name}");
            Some(uri)
        }
        Ok(_) => panic!("FUTURE_TEST_MONGODB_URI is set but empty for live MongoDB test {test_name}"),
        Err(error) if required => panic!(
            "FUTURE_REQUIRE_LIVE_MONGODB=1 but FUTURE_TEST_MONGODB_URI is unavailable for {test_name}: {error}"
        ),
        Err(_) => {
            eprintln!(
                "SKIPPED live MongoDB test {test_name}: set FUTURE_TEST_MONGODB_URI; CI requires it"
            );
            None
        }
    }
}
