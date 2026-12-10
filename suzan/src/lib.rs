//! Suzan (intake): her file moving and undo moved to Sally; her intake (watch folders and
//! `suzan add`) comes next.

/// Suzan's profile (who she is, what she does).
pub const PROFILE: &str = include_str!("../PROFILE.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn profile_names_me() {
        assert!(super::PROFILE.contains("name = \"suzan\""));
    }
}
