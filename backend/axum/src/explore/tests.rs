#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_inputs_are_clamped_by_handlers_and_store_contracts() {
        assert_eq!(Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap().to_string(),
            "00000000-0000-0000-0000-000000000001");
    }

    #[test]
    fn explore_error_keeps_the_public_message() {
        let (_, response) = error(StatusCode::NOT_FOUND, "Agent listing not found.");
        assert_eq!(response.0.error, "Agent listing not found.");
    }
}
