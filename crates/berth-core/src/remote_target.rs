use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TargetSource {
    Env,
    Setting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoteTarget {
    pub destination: String,
    pub source: TargetSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefusedTarget {
    pub value: String,
    pub source: TargetSource,
}

pub fn choose(
    env: Option<&str>,
    setting: Option<&str>,
) -> Result<Option<RemoteTarget>, RefusedTarget> {
    let picked = [(env, TargetSource::Env), (setting, TargetSource::Setting)]
        .into_iter()
        .find_map(|(value, source)| {
            let value = value?.trim();
            (!value.is_empty()).then(|| (value.to_string(), source))
        });
    match picked {
        None => Ok(None),
        Some((value, source)) if value.starts_with('-') => Err(RefusedTarget { value, source }),
        Some((destination, source)) => Ok(Some(RemoteTarget {
            destination,
            source,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_env_var_wins_and_an_empty_setting_means_this_machine() {
        let env_target = RemoteTarget {
            destination: "dev@ci".to_string(),
            source: TargetSource::Env,
        };
        assert_eq!(
            choose(Some("dev@ci"), Some("ana@box")),
            Ok(Some(env_target))
        );
        assert_eq!(
            choose(Some(""), Some(" ana@box ")),
            Ok(Some(RemoteTarget {
                destination: "ana@box".to_string(),
                source: TargetSource::Setting,
            }))
        );
        assert_eq!(choose(None, Some("  ")), Ok(None));
        assert_eq!(choose(None, None), Ok(None));
    }

    #[test]
    fn a_value_starting_with_a_dash_is_refused() {
        assert_eq!(
            choose(None, Some("-oProxyCommand=calc")),
            Err(RefusedTarget {
                value: "-oProxyCommand=calc".to_string(),
                source: TargetSource::Setting,
            })
        );
        assert_eq!(
            choose(Some("-v"), Some("ana@box")),
            Err(RefusedTarget {
                value: "-v".to_string(),
                source: TargetSource::Env,
            })
        );
    }
}
