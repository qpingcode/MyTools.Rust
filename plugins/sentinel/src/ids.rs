//! Guard ids are GUIDs, generated when Sentinel creates a script, so the state and history
//! keep following a guard when its name or file name changes.

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_distinct_guids() {
        let (a, b) = (super::new_id(), super::new_id());
        assert!(uuid::Uuid::parse_str(&a).is_ok());
        assert_ne!(a, b);
    }
}
