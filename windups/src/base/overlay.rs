//! Config files: shipped defaults overlaid by the user's file, one table deep (a user table
//! extends the default table of the same name, a user value replaces the default). A missing
//! user file means the defaults, like a person with no notes yet.
use std::path::Path;

/// Parses `defaults`, overlays `user` when it can be read, and deserializes the result.
/// `who` names the windup in error messages.
pub fn load<T: serde::de::DeserializeOwned>(
    defaults: &str,
    user: Option<&Path>,
    who: &str,
) -> Result<T, String> {
    let mut t: toml::Table =
        toml::from_str(defaults).map_err(|e| format!("{who} default config: {e}"))?;
    if let Some(text) = user.and_then(|p| std::fs::read_to_string(p).ok()) {
        let u: toml::Table = toml::from_str(&text).map_err(|e| format!("{who} config: {e}"))?;
        for (k, v) in u {
            match (t.get_mut(&k), v) {
                (Some(toml::Value::Table(a)), toml::Value::Table(b)) => a.extend(b),
                (_, v) => {
                    t.insert(k, v);
                }
            }
        }
    }
    toml::Value::Table(t)
        .try_into()
        .map_err(|e| format!("{who} config: {e}"))
}

#[cfg(test)]
mod tests {
    #[derive(serde::Deserialize, Debug)]
    struct C {
        a: A,
    }
    #[derive(serde::Deserialize, Debug)]
    struct A {
        x: i64,
        y: i64,
    }

    #[test]
    fn a_user_table_extends_the_default_one() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("c.toml");
        std::fs::write(&p, "[a]\ny = 5\n").unwrap();
        let c: C = super::load("[a]\nx = 1\ny = 2\n", Some(&p), "t").unwrap();
        assert_eq!((c.a.x, c.a.y), (1, 5));
        let c: C = super::load("[a]\nx = 1\ny = 2\n", Some(&d.path().join("none")), "t").unwrap();
        assert_eq!(c.a.y, 2);
    }
}
