use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Operating system used to evaluate Mojang library rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Linux,
    MacOs,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }

    pub fn mojang_name(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::MacOs => "osx",
        }
    }
}

/// CPU architecture used to evaluate Mojang library rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arch {
    X86_64,
    X86,
    Aarch64,
}

impl Arch {
    pub fn current() -> Self {
        if cfg!(target_arch = "aarch64") {
            Self::Aarch64
        } else if cfg!(target_arch = "x86") {
            Self::X86
        } else {
            Self::X86_64
        }
    }

    pub fn mojang_name(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::X86 => "x86",
            Self::Aarch64 => "arm64",
        }
    }
}

/// Platform the installer resolves libraries and Java for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    pub fn current() -> Self {
        Self {
            os: Os::current(),
            arch: Arch::current(),
        }
    }

    /// Key of this platform in Mojang's Java runtime index.
    pub fn java_index_key(self) -> Option<&'static str> {
        match (self.os, self.arch) {
            (Os::Linux, Arch::X86_64) => Some("linux"),
            (Os::Windows, Arch::X86_64) => Some("windows-x64"),
            (Os::MacOs, Arch::X86_64) => Some("mac-os"),
            (Os::MacOs, Arch::Aarch64) => Some("mac-os-arm64"),
            _ => None,
        }
    }

    pub fn java_executable_name(self) -> &'static str {
        if self.os == Os::Windows {
            "java.exe"
        } else {
            "java"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    Allow,
    Disallow,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct OsRule {
    pub name: Option<String>,
    pub version: Option<String>,
    pub arch: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rule {
    pub action: RuleAction,
    pub os: Option<OsRule>,
    pub features: Option<BTreeMap<String, bool>>,
}

/// Evaluates Mojang's ordered rules; the last matching rule wins.
///
/// A library without rules is allowed. Features not present in `features`
/// count as disabled.
pub fn rules_allow(rules: &[Rule], platform: Platform, features: &BTreeMap<String, bool>) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for rule in rules {
        if rule_matches(rule, platform, features) {
            allowed = rule.action == RuleAction::Allow;
        }
    }
    allowed
}

fn rule_matches(rule: &Rule, platform: Platform, features: &BTreeMap<String, bool>) -> bool {
    let os_matches = rule.os.as_ref().is_none_or(|os| {
        os.name
            .as_deref()
            .is_none_or(|name| name == platform.os.mojang_name())
            && os.version.is_none()
            && os
                .arch
                .as_deref()
                .is_none_or(|arch| arch == platform.arch.mojang_name())
    });
    let features_match = rule.features.as_ref().is_none_or(|required| {
        required
            .iter()
            .all(|(name, enabled)| features.get(name).copied().unwrap_or(false) == *enabled)
    });
    os_matches && features_match
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(action: RuleAction, name: Option<&str>, arch: Option<&str>) -> Rule {
        Rule {
            action,
            os: Some(OsRule {
                name: name.map(str::to_owned),
                version: None,
                arch: arch.map(str::to_owned),
            }),
            features: None,
        }
    }

    fn linux() -> Platform {
        Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        }
    }

    #[test]
    fn allows_libraries_without_rules() {
        assert!(rules_allow(&[], linux(), &BTreeMap::new()));
    }

    #[test]
    fn allows_matching_os_and_rejects_others() {
        let only_windows = [rule(RuleAction::Allow, Some("windows"), None)];
        assert!(!rules_allow(&only_windows, linux(), &BTreeMap::new()));
    }

    #[test]
    fn rejects_rule_with_different_arch() {
        let x86_only = [rule(RuleAction::Allow, Some("linux"), Some("x86"))];
        assert!(!rules_allow(&x86_only, linux(), &BTreeMap::new()));

        let arm_only = [rule(RuleAction::Allow, Some("linux"), Some("arm64"))];
        assert!(!rules_allow(&arm_only, linux(), &BTreeMap::new()));

        let x64 = [rule(RuleAction::Allow, Some("linux"), Some("x86_64"))];
        assert!(rules_allow(&x64, linux(), &BTreeMap::new()));
    }

    #[test]
    fn last_matching_rule_wins() {
        let rules = [
            rule(RuleAction::Allow, None, None),
            rule(RuleAction::Disallow, Some("linux"), None),
        ];
        assert!(!rules_allow(&rules, linux(), &BTreeMap::new()));
    }

    #[test]
    fn version_rule_never_matches() {
        let rules = [Rule {
            action: RuleAction::Allow,
            os: Some(OsRule {
                name: Some("linux".to_owned()),
                version: Some("^10\\.".to_owned()),
                arch: None,
            }),
            features: None,
        }];
        assert!(!rules_allow(&rules, linux(), &BTreeMap::new()));
    }

    #[test]
    fn features_default_to_disabled() {
        let mut required = BTreeMap::new();
        required.insert("has_custom_resolution".to_owned(), true);
        let rules = [Rule {
            action: RuleAction::Allow,
            os: None,
            features: Some(required.clone()),
        }];
        assert!(!rules_allow(&rules, linux(), &BTreeMap::new()));

        let mut enabled = BTreeMap::new();
        enabled.insert("has_custom_resolution".to_owned(), true);
        assert!(rules_allow(&rules, linux(), &enabled));
    }
}
