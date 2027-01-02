//! What the shipped lock file promises.
const POLICY: &str = include_str!("../assets/policy.yaml");

#[test]
fn risky_tools_ask_and_secrets_are_denied() {
    for tool in ["terminal", "execute_code", "write_file", "patch"] {
        assert!(POLICY.contains(&format!("\n    {tool}: ask\n")), "{tool}");
    }
    for tool in ["write_file", "patch"] {
        for path in ["*/.hermes/*", "*/.ssh/*", "*.env", "*.pem", "*.key"] {
            assert!(POLICY.contains(&format!("\"{tool}(path={path})\": deny")), "{tool} {path}");
        }
    }
    assert!(POLICY.contains("mode: manual"));
}
