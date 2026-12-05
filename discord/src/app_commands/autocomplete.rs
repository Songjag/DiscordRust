//! Autocomplete providers for String, Integer and Number slash parameters.
use std::{future::Future, pin::Pin, sync::Arc};

use serenity::builder::CreateAutocompleteResponse;
use serenity::model::application::{CommandData, CommandDataOptionValue, CommandOptionType};

use crate::app_commands::{SlashCommand, SlashOptionKind, SlashParameter};
use crate::error::Result;
use crate::ext::commands::Context;

/// Value offered by an autocomplete provider (never a raw Serenity type).
#[derive(Clone, Debug, PartialEq)]
pub enum AutocompleteValue {
    /// A string choice value.
    String(String),
    /// An integer choice value, represented without floating-point conversion.
    Integer(i64),
    /// A floating-point choice value, validated before sending to Discord.
    Number(f64),
}
impl From<f64> for AutocompleteValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}
impl From<String> for AutocompleteValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}
impl From<i64> for AutocompleteValue {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

/// A label and typed value. Providers normally return pairs, not this type.
#[derive(Clone, Debug, PartialEq)]
pub struct AutocompleteChoice {
    /// Label displayed in the suggestion list.
    pub name: String,
    /// Typed value submitted when the user chooses this suggestion.
    pub value: AutocompleteValue,
}

/// Provider output: plain Vec pairs or the framework Result of Vec pairs.
pub trait IntoAutocompleteChoices {
    /// Convert provider output into typed choices, preserving any provider error.
    fn into_autocomplete_choices(self) -> Result<Vec<AutocompleteChoice>>;
}
impl<T: Into<AutocompleteValue>> IntoAutocompleteChoices for Vec<(String, T)> {
    fn into_autocomplete_choices(self) -> Result<Vec<AutocompleteChoice>> {
        Ok(self
            .into_iter()
            .map(|(name, value)| AutocompleteChoice {
                name,
                value: value.into(),
            })
            .collect())
    }
}
impl<T: Into<AutocompleteValue>> IntoAutocompleteChoices for Result<Vec<(String, T)>> {
    fn into_autocomplete_choices(self) -> Result<Vec<AutocompleteChoice>> {
        self?.into_autocomplete_choices()
    }
}

/// Asynchronous suggestion provider receiving the context and focused option text.
pub type AutocompleteCallback = Arc<
    dyn Fn(Context, String) -> Pin<Box<dyn Future<Output = Result<Vec<AutocompleteChoice>>> + Send>>
        + Send
        + Sync,
>;

/// Cloneable provider attached to a parameter.
#[derive(Clone)]
pub struct AutocompleteProvider(pub AutocompleteCallback);
impl std::fmt::Debug for AutocompleteProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AutocompleteProvider(..)")
    }
}

/// Validate the partial payload without requiring absent, not-yet-entered arguments.
/// Exactly one focused option is allowed, and its name/kind must match metadata.
pub(crate) fn focused_parameter<'a>(
    command: &'a SlashCommand,
    data: &CommandData,
) -> Result<(&'a SlashParameter, String)> {
    let fail = |reason| crate::app_commands::group::route_error(&data.name, reason);
    let mut seen = std::collections::HashSet::new();
    let mut focused = None;
    for option in &data.options {
        if !seen.insert(&option.name) {
            return Err(fail("duplicate autocomplete option"));
        }
        let parameter = command
            .options
            .iter()
            .find(|parameter| parameter.name == option.name)
            .ok_or_else(|| fail("unknown autocomplete parameter"))?;
        if let CommandDataOptionValue::Autocomplete { kind, value } = &option.value {
            if focused.is_some() {
                return Err(fail("multiple focused options"));
            }
            let valid_kind = matches!(
                (parameter.kind, kind),
                (SlashOptionKind::String, CommandOptionType::String)
                    | (SlashOptionKind::Integer, CommandOptionType::Integer)
                    | (SlashOptionKind::Number, CommandOptionType::Number)
            );
            if !valid_kind || parameter.autocomplete.is_none() {
                return Err(fail("parameter has no matching autocomplete provider"));
            }
            focused = Some((parameter, value.clone()));
        } else if option.kind() != parameter.discord_kind() {
            return Err(fail("wrong autocomplete option kind"));
        }
    }
    focused.ok_or_else(|| fail("missing focused option"))
}

/// Run in a task so a provider panic cannot unwind the gateway dispatcher.
pub(crate) async fn run_provider<F>(
    future: F,
    parameter: &SlashParameter,
) -> Vec<AutocompleteChoice>
where
    F: Future<Output = Result<Vec<AutocompleteChoice>>> + Send + 'static,
{
    match tokio::spawn(future).await {
        Ok(Ok(choices)) => sanitize(choices, parameter),
        Ok(Err(error)) => {
            tracing::warn!(%error, "autocomplete provider failed");
            Vec::new()
        }
        Err(error) => {
            tracing::warn!(%error, "autocomplete provider task failed");
            Vec::new()
        }
    }
}

fn sanitize(
    choices: Vec<AutocompleteChoice>,
    parameter: &SlashParameter,
) -> Vec<AutocompleteChoice> {
    let mut seen = std::collections::HashSet::new();
    choices
        .into_iter()
        .filter(|choice| {
            if choice.name.is_empty() || choice.name.chars().count() > 100 {
                return false;
            }
            let (measure, key) = match (&choice.value, parameter.kind) {
                (AutocompleteValue::String(value), SlashOptionKind::String)
                    if value.chars().count() <= 100 =>
                {
                    (value.chars().count() as f64, value.clone())
                }
                (AutocompleteValue::Integer(value), SlashOptionKind::Integer)
                    if value.unsigned_abs() <= 9_007_199_254_740_992 =>
                {
                    (*value as f64, value.to_string())
                }
                (AutocompleteValue::Number(value), SlashOptionKind::Number)
                    if value.is_finite() && value.abs() <= 9_007_199_254_740_992.0 =>
                {
                    // Normalize signed zero so equivalent numeric values deduplicate.
                    (
                        *value,
                        if *value == 0.0 {
                            "0".into()
                        } else {
                            value.to_string()
                        },
                    )
                }
                _ => return false,
            };
            if parameter.min.is_some_and(|min| measure < min)
                || parameter.max.is_some_and(|max| measure > max)
            {
                return false;
            }
            seen.insert(key)
        })
        .take(25)
        .collect()
}

pub(crate) fn response(choices: Vec<AutocompleteChoice>) -> CreateAutocompleteResponse {
    choices.into_iter().fold(
        CreateAutocompleteResponse::new(),
        |response, choice| match choice.value {
            AutocompleteValue::String(value) => response.add_string_choice(choice.name, value),
            AutocompleteValue::Integer(value) => response.add_int_choice(choice.name, value),
            AutocompleteValue::Number(value) => response.add_number_choice(choice.name, value),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_commands::{CommandTree, SlashCommandGroup};
    use serenity::json::{from_value, json, to_value, Value};
    use serenity::model::application::CommandType;

    fn parameter() -> SlashParameter {
        SlashParameter::new::<String>("fruit", "Fruit")
            .autocomplete(Arc::new(|_, _| Box::pin(async { Ok(Vec::new()) })))
    }
    fn command() -> SlashCommand {
        SlashCommand::builder(
            "pick",
            "Pick",
            Arc::new(|_| Box::pin(async { panic!("autocomplete must not invoke command") })),
        )
        .option(parameter())
        // Missing required normal args must not prevent suggestions.
        .option(SlashParameter::new::<i64>("required", "Required later"))
        .build()
    }
    fn payload(name: &str, options: Value) -> CommandData {
        from_value(json!({"id":"1", "name":name, "type":1, "options":options})).unwrap()
    }
    fn string(name: &str, value: &str) -> AutocompleteChoice {
        AutocompleteChoice {
            name: name.into(),
            value: AutocompleteValue::String(value.into()),
        }
    }

    #[test]
    fn sync_marks_standalone_and_grouped_options_autocomplete() {
        let mut tree = CommandTree::new();
        tree.add_command(command()).unwrap();
        let mut group = SlashCommandGroup::new("demo", "Demo");
        group.add_command(command()).unwrap();
        tree.add_group(group).unwrap();
        let definitions = tree.sync_plan(None).unwrap();
        let definitions: Vec<_> = definitions[&None]
            .iter()
            .map(|definition| to_value(definition).unwrap())
            .collect();
        assert_eq!(
            definitions[0]["options"][0]["options"][0]["autocomplete"],
            true
        );
        assert_eq!(definitions[1]["options"][0]["autocomplete"], true);
        let integer = SlashParameter::new::<Option<i64>>("count", "Count")
            .autocomplete(Arc::new(|_, _| Box::pin(async { Ok(Vec::new()) })));
        let definition = to_value(integer.create_option()).unwrap();
        assert_eq!(definition["autocomplete"], true);
        assert_eq!(definition["type"], 4);
        assert_eq!(definition["required"], false);
    }

    #[test]
    fn routes_standalone_grouped_and_guild_focused_partial_payloads() {
        let guild = crate::model::GuildId::new(99);
        let mut tree = CommandTree::new();
        tree.add_command(command()).unwrap();
        let mut group = SlashCommandGroup::new("demo", "Demo").guild_id(guild);
        group.add_command(command()).unwrap();
        tree.add_group(group).unwrap();
        let focused = json!([{"name":"fruit", "type":3, "value":"ap", "focused":true}]);
        let mut standalone = payload("pick", focused.clone());
        let leaf = tree.route_partial(None, &mut standalone, true).unwrap();
        let (parameter, partial) = focused_parameter(&leaf, &standalone).unwrap();
        assert_eq!(parameter.name, "fruit");
        assert_eq!(partial, "ap");
        // The normal invoke route still rejects focused interactions.
        assert!(tree.route(None, &mut standalone).is_err());
        let mut grouped = payload(
            "demo",
            json!([{"name":"pick", "type":1, "options":focused}]),
        );
        let before = to_value(&grouped.resolved).unwrap();
        let leaf = tree.route_partial(Some(guild), &mut grouped, true).unwrap();
        assert_eq!(grouped.name, "demo pick");
        assert_eq!(focused_parameter(&leaf, &grouped).unwrap().1, "ap");
        assert_eq!(to_value(&grouped.resolved).unwrap(), before);
        let mut wrong_scope = payload("demo", json!([{"name":"pick", "type":1, "options":[]}]));
        assert!(tree.route_partial(None, &mut wrong_scope, true).is_err());
    }

    #[test]
    fn integer_focus_passes_raw_partial_string_and_rejects_wrong_kind() {
        let mut command = command();
        command.options[0] = SlashParameter::new::<i64>("count", "Count")
            .autocomplete(Arc::new(|_, _| Box::pin(async { Ok(Vec::new()) })));
        let data = payload(
            "pick",
            json!([{"name":"count", "type":4, "value":"-", "focused":true}]),
        );
        assert_eq!(focused_parameter(&command, &data).unwrap().1, "-");
        let wrong = payload(
            "pick",
            json!([{"name":"count", "type":3, "value":"1", "focused":true}]),
        );
        assert!(focused_parameter(&command, &wrong).is_err());
    }

    #[tokio::test]
    async fn number_focus_and_fractional_wire_choices_validate_finite_discord_and_parameter_bounds()
    {
        let parameter = SlashParameter::new::<Option<f64>>("ratio", "Ratio")
            .autocomplete(Arc::new(|_, _| Box::pin(async { Ok(Vec::new()) })));
        let mut command = command();
        command.options[0] = parameter.clone();
        let data = payload(
            "pick",
            json!([{"name":"ratio", "type":10, "value":"-1.", "focused":true}]),
        );
        assert_eq!(focused_parameter(&command, &data).unwrap().1, "-1.");
        let wrong = payload(
            "pick",
            json!([{"name":"ratio", "type":4, "value":"1", "focused":true}]),
        );
        assert!(focused_parameter(&command, &wrong).is_err());
        let wire = to_value(parameter.create_option()).unwrap();
        assert_eq!(wire["type"], 10);
        assert_eq!(wire["autocomplete"], true);
        assert_eq!(wire["required"], false);
        let values = vec![
            ("Quarter".into(), -1.25_f64),
            ("Duplicate".into(), -1.25),
            ("Half".into(), 0.5),
            ("Zero".into(), 0.0),
            ("Negative zero".into(), -0.0),
            ("NaN".into(), f64::NAN),
            ("Infinity".into(), f64::INFINITY),
            ("Negative infinity".into(), f64::NEG_INFINITY),
            ("Huge".into(), 9_007_199_254_740_994.0),
            ("Negative huge".into(), -9_007_199_254_740_994.0),
            ("Upper Discord bound".into(), 9_007_199_254_740_992.0),
            ("Lower Discord bound".into(), -9_007_199_254_740_992.0),
        ];
        let choices = run_provider(async { values.into_autocomplete_choices() }, &parameter).await;
        assert_eq!(choices.len(), 5);
        let bounded = sanitize(choices.clone(), &parameter.min(-1.25).max(0.5));
        assert_eq!(bounded.len(), 3);
        let wire = to_value(response(bounded)).unwrap();
        assert_eq!(wire["choices"][0]["value"], -1.25);
        assert_eq!(wire["choices"][1]["value"], 0.5);
        assert_eq!(wire["choices"][2]["value"], 0.0);
        let integer = SlashParameter::new::<i64>("count", "Count");
        assert!(sanitize(choices, &integer).is_empty());
        let number = SlashParameter::new::<f64>("ratio", "Ratio");
        assert!(sanitize(
            vec![AutocompleteChoice {
                name: "Wrong".into(),
                value: AutocompleteValue::Integer(1)
            }],
            &number
        )
        .is_empty());
    }

    #[test]
    fn malformed_unknown_and_unfocused_requests_are_safe_errors() {
        let command = command();
        for options in [
            json!([]),
            json!([{"name":"fruit", "type":3, "value":"ap"}]),
            json!([{"name":"unknown", "type":3, "value":"ap", "focused":true}]),
            json!([{"name":"fruit", "type":4, "value":"1", "focused":true}]),
            json!([{"name":"required", "type":4, "value":"1", "focused":true}]),
            json!([{"name":"fruit", "type":3, "value":"a", "focused":true}, {"name":"fruit", "type":3, "value":"b", "focused":true}]),
            json!([{"name":"fruit", "type":3, "value":"a", "focused":true}, {"name":"required", "type":3, "value":"bad"}]),
            json!([{"name":"fruit", "type":3, "value":"a", "focused":true}, {"name":"unknown", "type":3, "value":"x"}]),
        ] {
            assert!(focused_parameter(&command, &payload("pick", options)).is_err());
        }
        let mut tree = CommandTree::new();
        tree.add_command(command).unwrap();
        let mut unknown = payload("unknown", json!([]));
        assert!(tree.route_partial(None, &mut unknown, true).is_err());
        unknown.kind = CommandType::User;
        assert!(tree.route_partial(None, &mut unknown, true).is_err());
        let mut nested = payload("pick", json!([{"name":"child", "type":1, "options":[]}]));
        assert!(tree.route_partial(None, &mut nested, true).is_err());
    }

    #[tokio::test]
    async fn caps_at_25_valid_choices_not_25_raw_items() {
        let choices = std::iter::once(string("", "invalid"))
            .chain(std::iter::once(string(&"x".repeat(101), "invalid")))
            .chain(std::iter::once(string("too long", &"x".repeat(101))))
            .chain((0..40).map(|value| string(&format!("Fruit {value}"), &value.to_string())))
            .collect();
        let choices = run_provider(async { Ok(choices) }, &parameter()).await;
        assert_eq!(choices.len(), 25);
        assert_eq!(choices[0].name, "Fruit 0");
        assert_eq!(choices[24].name, "Fruit 24");
        let wire = to_value(serenity::builder::CreateInteractionResponse::Autocomplete(
            response(choices),
        ))
        .unwrap();
        assert_eq!(wire["type"], 8);
        assert_eq!(wire["data"]["choices"].as_array().unwrap().len(), 25);
        assert_eq!(wire["data"]["choices"][0]["value"], "0");
    }

    #[tokio::test]
    async fn integer_values_and_bounds_are_preserved_in_wire_response() {
        let parameter = SlashParameter::new::<i64>("count", "Count")
            .min(1.0)
            .max(5.0);
        let values = vec![
            ("Zero".into(), 0_i64),
            ("Three".into(), 3),
            ("Three duplicate".into(), 3),
            ("Six".into(), 6),
            ("Huge".into(), i64::MAX),
        ];
        let choices = run_provider(async { values.into_autocomplete_choices() }, &parameter).await;
        assert_eq!(choices.len(), 1);
        let wire = to_value(response(choices)).unwrap();
        assert_eq!(wire["choices"][0]["value"], 3);
        assert!(sanitize(vec![string("Wrong type", "3")], &parameter).is_empty());
        // Only static registration is i32-limited; autocomplete has an i64 builder.
        let wide = vec![("Beyond i32".into(), 2_147_483_648_i64)]
            .into_autocomplete_choices()
            .unwrap();
        let wide = sanitize(wide, &SlashParameter::new::<i64>("count", "Count"));
        assert_eq!(
            to_value(response(wide)).unwrap()["choices"][0]["value"].as_i64(),
            Some(2_147_483_648)
        );
        let parameter = SlashParameter::new::<String>("text", "Text")
            .min(2.0)
            .max(2.0);
        assert_eq!(
            sanitize(
                vec![string("Unicode", "é🙂"), string("Short", "a")],
                &parameter
            )
            .len(),
            1
        );
    }

    #[tokio::test]
    async fn provider_errors_and_panics_become_empty_choices() {
        let parameter = parameter();
        let error = run_provider(
            async { Err(crate::error::Error::other("provider failed")) },
            &parameter,
        )
        .await;
        assert!(error.is_empty());
        let panic = run_provider(async { panic!("provider panic") }, &parameter).await;
        assert!(panic.is_empty());
        let result: Result<Vec<(String, String)>> = Ok(vec![("Apple".into(), "apple".into())]);
        assert_eq!(result.into_autocomplete_choices().unwrap().len(), 1);
        let wire = to_value(response(error)).unwrap();
        assert!(wire["choices"].as_array().unwrap().is_empty());
    }
}
