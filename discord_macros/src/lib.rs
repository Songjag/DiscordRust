//! Proc-macros cho discord framework — phong cách discord.py.
//!
//! Macro chuẩn theo DESIGN.md:
//! `#[command]`, `#[slash]`, `#[hybrid]`, `#[group]`, `#[cog]`,
//! `#[view]`, `#[button]`, `#[select]`, `#[modal]`, `#[event]`,
//! `#[listener]`, `#[check]`, `#[on_error]`, `#[setup]`, derive `Choices`.

#![warn(missing_docs)]

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use syn::{
    parse::Parser, parse_macro_input, punctuated::Punctuated, token::Comma, Block, Expr, ExprArray,
    ExprLit, FnArg, Ident, ImplItem, ItemFn, ItemImpl, ItemStruct, Lit, Pat, PatType, Stmt, Type,
};

/// Define a repeating background task: `#[r#loop(minutes = 5)]`.
///
/// Use `times = ["07:00", "18:30"]` for fixed daily times, optionally with
/// `timezone = "Europe/Berlin"` (UTC by default). The same time-zone option
/// also works with a single `time = "07:00"`. Duplicate times run only once;
/// nonexistent DST times are skipped and ambiguous times use the earlier instant.
#[proc_macro_attribute]
pub fn r#loop(attr: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    task_loop_logic(attr.into(), function)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn task_interval(attr: proc_macro2::TokenStream) -> syn::Result<std::time::Duration> {
    let args = Punctuated::<syn::MetaNameValue, Comma>::parse_terminated.parse2(attr)?;
    let exactly_one = || {
        syn::Error::new(
            Span::call_site(),
            "expected exactly one of seconds, minutes, or hours",
        )
    };
    if args.len() != 1 {
        return Err(exactly_one());
    }
    let arg = args.first().ok_or_else(exactly_one)?;
    let scale = if arg.path.is_ident("seconds") {
        1.0
    } else if arg.path.is_ident("minutes") {
        60.0
    } else if arg.path.is_ident("hours") {
        3600.0
    } else {
        return Err(syn::Error::new_spanned(
            &arg.path,
            "expected seconds, minutes, or hours",
        ));
    };
    let invalid = || {
        syn::Error::new_spanned(&arg.value, "task interval must be a positive, finite numeric literal representable as a nonzero Duration")
    };
    let Expr::Lit(value) = &arg.value else {
        return Err(invalid());
    };
    let count: f64 = match &value.lit {
        Lit::Int(value) if value.suffix().is_empty() => value.base10_parse()?,
        Lit::Float(value) if value.suffix().is_empty() => value.base10_parse()?,
        _ => return Err(invalid()),
    };
    let period = std::time::Duration::try_from_secs_f64(count * scale).map_err(|_| invalid())?;
    if period.is_zero() {
        return Err(invalid());
    }
    Ok(period)
}

fn task_loop_logic(
    attr: proc_macro2::TokenStream,
    mut function: ItemFn,
) -> syn::Result<proc_macro2::TokenStream> {
    let args = Punctuated::<syn::MetaNameValue, Comma>::parse_terminated.parse2(attr)?;
    let mut schedule = None;
    let mut before = None;
    let mut after = None;
    let mut error = None;
    let mut timezone = None;
    for arg in args {
        let hook = if arg.path.is_ident("before_loop") {
            &mut before
        } else if arg.path.is_ident("after_loop") {
            &mut after
        } else if arg.path.is_ident("error") {
            &mut error
        } else if arg.path.is_ident("timezone") {
            &mut timezone
        } else {
            if !["seconds", "minutes", "hours", "time", "times"]
                .iter()
                .any(|name| arg.path.is_ident(name))
            {
                return Err(syn::Error::new_spanned(arg.path, "unknown task option"));
            }
            if schedule.replace(arg.clone()).is_some() {
                return Err(syn::Error::new_spanned(
                    arg,
                    "expected one schedule: seconds, minutes, hours, time, or times",
                ));
            }
            continue;
        };
        if hook.replace(arg.value).is_some() {
            return Err(syn::Error::new_spanned(arg.path, "duplicate task option"));
        }
    }
    let schedule =
        schedule.ok_or_else(|| syn::Error::new(Span::call_site(), "task schedule required"))?;
    let fixed = schedule.path.is_ident("time") || schedule.path.is_ident("times");
    if timezone.is_some() && !fixed {
        return Err(syn::Error::new_spanned(
            &schedule,
            "timezone requires time or times",
        ));
    }
    let timezone = timezone
        .map(|value| match value {
            Expr::Lit(ExprLit {
                lit: Lit::Str(zone),
                ..
            }) if !zone.value().is_empty() => Ok(zone),
            value => Err(syn::Error::new_spanned(
                value,
                "timezone must be a nonempty IANA time-zone string",
            )),
        })
        .transpose()?;
    if function.sig.asyncness.is_none()
        || function.sig.inputs.len() != 1
        || function.sig.receiver().is_some()
    {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "expected async fn with one Arc<BotState> argument returning Result<()>",
        ));
    }
    let name = function.sig.ident.clone();
    let vis = std::mem::replace(&mut function.vis, syn::Visibility::Inherited);
    let attrs = std::mem::take(&mut function.attrs);
    let callback = quote!(::std::sync::Arc::new(|state| ::std::boxed::Box::pin(#name(state))));
    let task = if fixed {
        let times = if schedule.path.is_ident("times") {
            match &schedule.value {
                Expr::Array(array) if !array.elems.is_empty() => array.elems.iter().collect(),
                value => {
                    return Err(syn::Error::new_spanned(
                        value,
                        "times must be a nonempty array of HH:MM strings",
                    ))
                }
            }
        } else {
            vec![&schedule.value]
        };
        let times = times
            .into_iter()
            .map(task_time)
            .collect::<syn::Result<Vec<_>>>()?;
        if schedule.path.is_ident("time") && timezone.is_none() {
            let (_, hour, minute) = times[0];
            quote!(::discord::ext::tasks::TaskLoop::daily_utc(stringify!(#name), #hour, #minute, #callback))
        } else {
            let times = times.iter().map(|(time, _, _)| time);
            let timezone = timezone.unwrap_or_else(|| syn::LitStr::new("UTC", Span::call_site()));
            quote!(::discord::ext::tasks::TaskLoop::at_times(stringify!(#name), &[#(#times),*], #timezone, #callback))
        }
    } else {
        let period = task_interval(quote!(#schedule))?;
        let seconds = period.as_secs();
        let nanos = period.subsec_nanos();
        quote!(::discord::ext::tasks::TaskLoop::new(stringify!(#name), ::std::time::Duration::new(#seconds, #nanos), #callback))
    };
    let lifecycle = |hook: Option<Expr>| match hook {
        Some(hook) => {
            quote!(Some(::std::sync::Arc::new(|state| ::std::boxed::Box::pin(async move { (#hook)(state).await }))))
        }
        None => quote!(None),
    };
    let configure = if before.is_some() || after.is_some() || error.is_some() {
        let before = lifecycle(before);
        let after = lifecycle(after);
        let error = match error {
            Some(hook) => {
                quote!(Some(::std::sync::Arc::new(|state, error| ::std::boxed::Box::pin(async move { (#hook)(state, error).await }))))
            }
            None => quote!(None),
        };
        quote! {
            let mut task = #task?;
            task.configure_hooks(#before, #after, #error);
            Ok(task)
        }
    } else {
        task
    };
    Ok(quote! {
        #(#attrs)*
        #vis fn #name() -> ::discord::error::Result<::discord::ext::tasks::TaskLoop> {
            #function
            #configure
        }
    })
}

fn task_time(value: &Expr) -> syn::Result<(&syn::LitStr, u32, u32)> {
    let invalid =
        || syn::Error::new_spanned(value, "time must be a string in HH:MM format (00:00–23:59)");
    let Expr::Lit(ExprLit {
        lit: Lit::Str(time),
        ..
    }) = value
    else {
        return Err(invalid());
    };
    let text = time.value();
    let (hour, minute) = text.split_once(':').ok_or_else(invalid)?;
    let parse = |part: &str, limit| {
        (part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())
            .flatten()
            .filter(|value| *value < limit)
            .ok_or_else(invalid)
    };
    Ok((time, parse(hour, 24)?, parse(minute, 60)?))
}

// ── Attribute bag ─────────────────────────────────────────────────────────────

#[derive(Default)]
struct CmdAttrs {
    name: Option<String>,
    description: Option<String>,
    aliases: Vec<String>,
    hidden: bool,
    guild_only: bool,
    check: Option<Expr>,
    app_check: Option<Expr>,
    cooldown: Option<String>,
    error_handler: Option<Expr>,
    name_localizations: Vec<(String, String)>,
    description_localizations: Vec<(String, String)>,
    /// First localization parse/validation error, if any; the
    /// proc-macro entry points turn it into a `compile_error!`.
    localization_error: Option<String>,
    max_concurrency: Option<u32>,
    concurrency_per: Option<String>,
    concurrency_wait: bool,
    contexts: Option<Vec<String>>,
    installation_types: Option<Vec<String>>,
    default_member_permissions: Option<Vec<String>>,
}

/// Locale codes Discord accepts for command/option localizations.
const DISCORD_LOCALES: &[&str] = &[
    "id", "da", "de", "en-GB", "en-US", "es-ES", "es-419", "fr", "hr", "it", "lt", "hu", "nl",
    "no", "pl", "pt-BR", "ro", "fi", "sv-SE", "vi", "tr", "cs", "el", "bg", "ru", "uk", "hi", "th",
    "zh-CN", "ja", "zh-TW", "ko",
];

/// Parse a `locale=text; locale=text` localization list, as used by
/// `name_localizations = "..."` and `description_localizations = "..."`.
///
/// Strict: a malformed entry, an unknown locale code or a duplicate
/// locale is an error (surfaced as a compile error by the caller),
/// never silently dropped — previously a value containing `;` was
/// truncated without any signal, and a typo'd locale only failed as a
/// Discord 400 at sync time.
fn parse_localizations(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    for pair in text.split(';') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let Some((locale, value)) = pair.split_once('=') else {
            return Err(format!(
                "invalid localization entry \"{pair}\" (expected \"locale=text\")"
            ));
        };
        let locale = locale.trim();
        let value = value.trim();
        if !DISCORD_LOCALES.contains(&locale) {
            return Err(format!("unknown Discord locale \"{locale}\""));
        }
        if value.is_empty() {
            return Err(format!("empty localization text for locale \"{locale}\""));
        }
        if out.iter().any(|(known, _)| known == locale) {
            return Err(format!("duplicate localization for locale \"{locale}\""));
        }
        out.push((locale.to_owned(), value.to_owned()));
    }
    Ok(out)
}

/// Parse a `locale:Label=Text; ...` choice-localization list, as used
/// by `#[param(choice_localizations = "...")]`. Entries come back as
/// `(label, locale, text)`; strict like [`parse_localizations`].
fn parse_choice_localizations(text: &str) -> Result<Vec<(String, String, String)>, String> {
    let mut out = Vec::new();
    for entry in text.split(';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((locale, rest)) = entry.split_once(':') else {
            return Err(format!(
                "invalid choice localization \"{entry}\" (expected \"locale:Label=Text\")"
            ));
        };
        let Some((label, name)) = rest.split_once('=') else {
            return Err(format!(
                "invalid choice localization \"{entry}\" (expected \"locale:Label=Text\")"
            ));
        };
        let locale = locale.trim();
        if !DISCORD_LOCALES.contains(&locale) {
            return Err(format!("unknown Discord locale \"{locale}\""));
        }
        let label = label.trim();
        let name = name.trim();
        if label.is_empty() || name.is_empty() {
            return Err(format!(
                "choice localization \"{entry}\" needs a non-empty label and text"
            ));
        }
        out.push((label.to_owned(), locale.to_owned(), name.to_owned()));
    }
    Ok(out)
}

/// Build the `.max_concurrency(...)` builder call for a command, or an
/// empty token stream when the attribute is absent.
fn max_concurrency_call(
    number: Option<u32>,
    per: Option<&str>,
    wait: bool,
    hybrid_key: Option<&proc_macro2::TokenStream>,
) -> proc_macro2::TokenStream {
    let Some(number) = number else {
        return quote!();
    };
    if number == 0 {
        return quote!(compile_error!("max_concurrency must be at least 1"));
    }
    let key = hybrid_key.map(|key| quote!(.with_hybrid_key(#key)));
    let per = match per.unwrap_or("user") {
        "user" => quote!(User),
        "guild" => quote!(Guild),
        "channel" => quote!(Channel),
        "global" => quote!(Global),
        other => {
            let message = format!(
                "invalid max_concurrency per = \"{other}\" (expected \"user\", \"guild\", \"channel\" or \"global\")"
            );
            return quote!(compile_error!(#message));
        }
    };
    quote!(.max_concurrency(::discord::ext::commands::MaxConcurrency::new(#number).per(::discord::ext::commands::ConcurrencyScope::#per).wait(#wait) #key))
}

/// Permission names accepted by `default_member_permissions = "..."`,
/// mirroring `serenity::model::Permissions` flags (deprecated aliases
/// excluded).
const PERMISSION_NAMES: &[&str] = &[
    "CREATE_INSTANT_INVITE",
    "KICK_MEMBERS",
    "BAN_MEMBERS",
    "ADMINISTRATOR",
    "MANAGE_CHANNELS",
    "MANAGE_GUILD",
    "ADD_REACTIONS",
    "VIEW_AUDIT_LOG",
    "PRIORITY_SPEAKER",
    "STREAM",
    "VIEW_CHANNEL",
    "SEND_MESSAGES",
    "SEND_TTS_MESSAGES",
    "MANAGE_MESSAGES",
    "EMBED_LINKS",
    "ATTACH_FILES",
    "READ_MESSAGE_HISTORY",
    "MENTION_EVERYONE",
    "USE_EXTERNAL_EMOJIS",
    "VIEW_GUILD_INSIGHTS",
    "CONNECT",
    "SPEAK",
    "MUTE_MEMBERS",
    "DEAFEN_MEMBERS",
    "MOVE_MEMBERS",
    "USE_VAD",
    "CHANGE_NICKNAME",
    "MANAGE_NICKNAMES",
    "MANAGE_ROLES",
    "MANAGE_WEBHOOKS",
    "MANAGE_GUILD_EXPRESSIONS",
    "USE_APPLICATION_COMMANDS",
    "REQUEST_TO_SPEAK",
    "MANAGE_EVENTS",
    "MANAGE_THREADS",
    "CREATE_PUBLIC_THREADS",
    "CREATE_PRIVATE_THREADS",
    "USE_EXTERNAL_STICKERS",
    "SEND_MESSAGES_IN_THREADS",
    "USE_EMBEDDED_ACTIVITIES",
    "MODERATE_MEMBERS",
    "VIEW_CREATOR_MONETIZATION_ANALYTICS",
    "USE_SOUNDBOARD",
    "CREATE_GUILD_EXPRESSIONS",
    "CREATE_EVENTS",
    "USE_EXTERNAL_SOUNDS",
    "SEND_VOICE_MESSAGES",
    "SET_VOICE_CHANNEL_STATUS",
    "SEND_POLLS",
    "USE_EXTERNAL_APPS",
];

/// Parse `default_member_permissions = "MANAGE_GUILD | MANAGE_ROLES"`.
/// Strict: unknown or empty names are a compile error listing valid names.
fn parse_default_member_permissions(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split('|') {
        let name = part.trim();
        if name.is_empty() {
            return Err("default_member_permissions must not contain empty entries".to_owned());
        }
        if !PERMISSION_NAMES.contains(&name) {
            return Err(format!(
                "unknown permission \"{name}\" in default_member_permissions; valid names: {}",
                PERMISSION_NAMES.join(", ")
            ));
        }
        if !out.iter().any(|known| known == name) {
            out.push(name.to_owned());
        }
    }
    if out.is_empty() {
        return Err("default_member_permissions must name at least one permission".to_owned());
    }
    Ok(out)
}

/// Build the `.default_member_permissions(...)` builder call, or empty
/// tokens when the attribute is absent. Picker visibility only; runtime
/// permission checks remain the command author's job.
fn default_member_permissions_call(names: &Option<Vec<String>>) -> proc_macro2::TokenStream {
    let Some(names) = names else {
        return quote!();
    };
    let flags = names.iter().map(|name| {
        let ident = syn::Ident::new(name, proc_macro2::Span::call_site());
        quote!(::discord::model::Permissions::#ident)
    });
    quote!(.default_member_permissions(#(#flags)|*))
}

fn availability_call(
    contexts: &Option<Vec<String>>,
    installation_types: &Option<Vec<String>>,
) -> proc_macro2::TokenStream {
    let contexts = contexts.as_ref().map(|values| {
        let variants = values.iter().map(|value| match value.as_str() {
            "guild" => quote!(Guild),
            "bot_dm" => quote!(BotDm),
            _ => quote!(PrivateChannel),
        });
        quote!(.contexts(vec![#(::discord::app_commands::InteractionContext::#variants),*]))
    });
    let installations = installation_types.as_ref().map(|values| {
        let variants = values.iter().map(|value| if value == "guild" { quote!(Guild) } else { quote!(User) });
        quote!(.installation_types(vec![#(::discord::app_commands::InstallationContext::#variants),*]))
    });
    quote!(#contexts #installations)
}

fn parse_cmd_attrs(attr: &proc_macro2::TokenStream) -> CmdAttrs {
    let relexed = attr
        .to_string()
        .parse::<proc_macro2::TokenStream>()
        .unwrap_or_else(|_| attr.clone());
    let attr = &relexed;
    let mut out = CmdAttrs::default();
    let parser = Punctuated::<syn::Meta, Comma>::parse_terminated;
    let metas = match parser.parse2(attr.clone()) {
        Ok(m) => m,
        Err(_) => return out,
    };

    for meta in metas {
        match &meta {
            syn::Meta::NameValue(nv) => {
                let key = nv.path.get_ident().map(|i| i.to_string());
                match key.as_deref() {
                    Some("name") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            out.name = Some(s.value());
                        }
                    }
                    Some("description") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            out.description = Some(s.value());
                        }
                    }
                    Some("contexts") | Some("installation_types") => {
                        let allowed: &[&str] = if key.as_deref() == Some("contexts") {
                            &["guild", "bot_dm", "private_channel"]
                        } else {
                            &["guild", "user"]
                        };
                        let parsed = if let Expr::Array(array) = &nv.value {
                            array
                                .elems
                                .iter()
                                .map(|expr| {
                                    let value = if let Expr::Lit(ExprLit {
                                        lit: Lit::Str(value),
                                        ..
                                    }) = expr
                                    {
                                        value.value()
                                    } else {
                                        return Err("context entries must be strings".to_owned());
                                    };
                                    if allowed.contains(&value.as_str()) {
                                        Ok(value)
                                    } else {
                                        Err(format!("invalid command context: {value}"))
                                    }
                                })
                                .collect::<Result<Vec<_>, String>>()
                        } else {
                            Err("contexts/installation_types require an array of strings".into())
                        };
                        match parsed {
                            Ok(values) if !values.is_empty() => {
                                if key.as_deref() == Some("contexts") {
                                    out.contexts = Some(values);
                                } else {
                                    out.installation_types = Some(values);
                                }
                            }
                            Ok(_) => {
                                out.localization_error =
                                    Some("command contexts must not be empty".into())
                            }
                            Err(message) => out.localization_error = Some(message),
                        }
                    }
                    Some("default_member_permissions") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            match parse_default_member_permissions(&s.value()) {
                                Ok(names) => out.default_member_permissions = Some(names),
                                Err(message) => out.localization_error = Some(message),
                            }
                        } else {
                            out.localization_error = Some(
                                "default_member_permissions expects a string like \"MANAGE_GUILD\""
                                    .to_owned(),
                            );
                        }
                    }
                    Some("name_localizations") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            match parse_localizations(&s.value()) {
                                Ok(pairs) => out.name_localizations = pairs,
                                Err(message) => out.localization_error = Some(message),
                            }
                        }
                    }
                    Some("description_localizations") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            match parse_localizations(&s.value()) {
                                Ok(pairs) => out.description_localizations = pairs,
                                Err(message) => out.localization_error = Some(message),
                            }
                        }
                    }
                    Some("aliases") => {
                        if let Expr::Array(ExprArray { elems, .. }) = &nv.value {
                            for elem in elems {
                                if let Expr::Lit(ExprLit {
                                    lit: Lit::Str(s), ..
                                }) = elem
                                {
                                    out.aliases.push(s.value());
                                }
                            }
                        }
                    }
                    Some("alias") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            out.aliases.push(s.value());
                        }
                    }
                    Some("cooldown") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            out.cooldown = Some(s.value());
                        }
                    }
                    Some("check") => {
                        out.check = Some(nv.value.clone());
                    }
                    Some("app_check") => {
                        out.app_check = Some(nv.value.clone());
                    }
                    Some("error") => {
                        out.error_handler = Some(nv.value.clone());
                    }
                    Some("max_concurrency") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Int(i), ..
                        }) = &nv.value
                        {
                            out.max_concurrency = i.base10_parse().ok();
                        }
                    }
                    Some("per") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = &nv.value
                        {
                            out.concurrency_per = Some(s.value());
                        }
                    }
                    Some("wait") => {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Bool(b), ..
                        }) = &nv.value
                        {
                            out.concurrency_wait = b.value();
                        }
                    }
                    _ => {}
                }
            }
            syn::Meta::Path(p) if p.is_ident("hidden") => out.hidden = true,
            syn::Meta::Path(p) if p.is_ident("guild_only") => out.guild_only = true,
            syn::Meta::Path(p) if p.is_ident("wait") => out.concurrency_wait = true,
            syn::Meta::List(ml) if ml.path.is_ident("aliases") => {
                let items = Punctuated::<Expr, Comma>::parse_terminated.parse2(ml.tokens.clone());
                if let Ok(items) = items {
                    for item in items {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(s), ..
                        }) = item
                        {
                            out.aliases.push(s.value());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

// ── Extract doc-comment description ──────────────────────────────────────────

fn doc_description(attrs: &[syn::Attribute]) -> Option<String> {
    for attr in attrs {
        if attr.path().is_ident("doc") {
            if let syn::Meta::NameValue(nv) = &attr.meta {
                if let Expr::Lit(ExprLit {
                    lit: Lit::Str(s), ..
                }) = &nv.value
                {
                    let text = s.value();
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

// ── Auto-wrap: convert last expression to Result<()> ─────────────────────────

fn auto_wrap_block(block: &mut Block) {
    let needs_ok = match block.stmts.last_mut() {
        Some(Stmt::Expr(expr, None)) => {
            let original = expr.clone();
            *expr = syn::parse_quote! {
                <_ as discord::ext::commands::AutoResult>::auto_result(#original)
            };
            false
        }
        _ => true,
    };
    if needs_ok {
        block
            .stmts
            .push(Stmt::Expr(syn::parse_quote! { Ok(()) }, None));
    }
}

// ── Check wrapper: convert a #[check] fn to BoxedCheck ───────────────────────

fn generate_check(expr: &Expr) -> proc_macro2::TokenStream {
    match expr {
        Expr::Path(_) => {
            // Identifier — custom #[check] fn taking &Context -> bool
            quote! {
                {
                    struct __Check;
                    #[::discord::prelude::async_trait]
                    impl ::discord::ext::commands::Check for __Check {
                        async fn run(&self, ctx: &::discord::prelude::Context)
                            -> ::discord::prelude::Result<()>
                        {
                            if #expr(ctx).await {
                                Ok(())
                            } else {
                                Err(::discord::error::Error::Check(
                                    ::discord::error::CheckError::Custom {
                                        reason: "check failed".into(),
                                    },
                                ))
                            }
                        }
                    }
                    ::std::sync::Arc::new(__Check)
                        as ::discord::ext::commands::BoxedCheck
                }
            }
        }
        _ => {
            // Expression (e.g. has_permission(ADMINISTRATOR)) — returns BoxedCheck
            quote! { #expr }
        }
    }
}

fn generate_app_check(expr: &Expr) -> proc_macro2::TokenStream {
    let check = generate_check(expr);
    quote! {
        {
            struct __AppCheck(::discord::ext::commands::BoxedCheck);
            #[::discord::prelude::async_trait]
            impl ::discord::app_commands::checks::AppCheck for __AppCheck {
                async fn run(&self, ctx: &::discord::prelude::Context)
                    -> ::discord::prelude::Result<()>
                {
                    self.0.run(ctx).await
                }
            }
            ::std::sync::Arc::new(__AppCheck(#check))
                as ::discord::app_commands::checks::BoxedAppCheck
        }
    }
}

fn build_app_checks(check: &Option<Expr>, app_check: &Option<Expr>) -> proc_macro2::TokenStream {
    let mut tokens = quote!();
    if let Some(check) = check {
        let check = generate_app_check(check);
        tokens = quote!(#tokens .check(#check));
    }
    if let Some(check) = app_check {
        tokens = quote!(#tokens .check(#check));
    }
    tokens
}

// Generate a single conversion phase shared by standalone, hybrid and cog commands.
fn type_is(ty: &Type, name: &str) -> bool {
    matches!(ty, Type::Path(path) if path.path.segments.last().is_some_and(|segment| segment.ident == name))
}

fn prefix_prepare(
    params: &[&PatType],
    handler: proc_macro2::TokenStream,
    capture: proc_macro2::TokenStream,
) -> syn::Result<proc_macro2::TokenStream> {
    let ctx = Ident::new("__ctx", Span::mixed_site());
    let args = Ident::new("__args", Span::mixed_site());
    let mut statements = Vec::new();
    let mut names = Vec::new();
    for (i, param) in params.iter().enumerate() {
        let Pat::Ident(pat) = param.pat.as_ref() else {
            return Err(syn::Error::new_spanned(
                &param.pat,
                "expected a named command parameter",
            ));
        };
        let name = &pat.ident;
        let name_str = name.to_string();
        let ty = &param.ty;
        let rest = param.attrs.iter().any(|attr| attr.path().is_ident("rest"));
        let flags = param.attrs.iter().any(|attr| attr.path().is_ident("flags"));
        let greedy = type_is(ty, "Vec");
        if usize::from(rest) + usize::from(flags) + usize::from(greedy) > 1 {
            return Err(syn::Error::new_spanned(
                param,
                "#[rest], #[flags] and Vec<T> cannot be combined on one parameter",
            ));
        }
        if (rest || flags) && i + 1 != params.len() {
            return Err(syn::Error::new_spanned(
                param,
                "#[rest] and #[flags] must be the final prefix parameter",
            ));
        }
        if greedy
            && i + 1 != params.len()
            && !(i + 2 == params.len()
                && params[i + 1]
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("rest")))
        {
            return Err(syn::Error::new_spanned(
                param,
                "Vec<T> must be final or immediately before a final #[rest] parameter",
            ));
        }
        let optional = type_is(ty, "Option");
        let expression = if rest && optional {
            quote!({ let tail = #args.rest(); (!tail.is_empty()).then(|| tail.to_owned()) })
        } else if rest {
            quote!(#args.rest().to_owned())
        } else if flags {
            quote!(<#ty as ::discord::ext::commands::FlagArguments>::parse_flags(&#ctx, #args.rest()).await?)
        } else if greedy {
            quote!(#args.greedy(&#ctx).await)
        } else if optional {
            quote!(#args.optional(&#ctx).await?)
        } else {
            quote!(#args.required(&#ctx, #name_str).await?)
        };
        statements.push(quote!(let #name: #ty = #expression;));
        names.push(name);
    }
    let cursor = (!params.is_empty()).then(|| {
        quote!(
            #[allow(unused_mut)]
            let mut #args = ::discord::ext::commands::PrefixArguments::new(#ctx.args());
        )
    });
    Ok(quote! {
        ::std::sync::Arc::new(move |#ctx: ::discord::prelude::Context| {
            #capture
            Box::pin(async move {
                #cursor
                #(#statements)*
                let prepared: ::discord::ext::commands::command::PreparedCommand =
                    Box::pin(async move { #handler(#ctx, #(#names),*).await });
                Ok(prepared)
            })
        })
    })
}

// ── Build check + cooldown chain for Command builder ─────────────────────────

fn build_check_cooldown(
    check: &Option<Expr>,
    cooldown: &Option<String>,
) -> proc_macro2::TokenStream {
    build_check_cooldown_with_key(check, cooldown, None)
}

fn build_check_cooldown_with_key(
    check: &Option<Expr>,
    cooldown: &Option<String>,
    hybrid_key: Option<&proc_macro2::TokenStream>,
) -> proc_macro2::TokenStream {
    let key = hybrid_key.map(|key| quote!(.with_hybrid_key(#key)));
    let mut tokens = quote! {};

    if let Some(check_expr) = check {
        let check_code = generate_check(check_expr);
        tokens = quote! { #tokens .check(#check_code) };
    }

    if let Some(cd) = cooldown {
        tokens = quote! { #tokens .cooldown(
            ::discord::ext::commands::Cooldown::parse(#cd)
                .expect("invalid cooldown specification") #key
        ) };
    }

    tokens
}

// ── #[command] ───────────────────────────────────────────────────────────────

/// Define a prefix-command constructor from an async handler receiving `Context`.
/// Arguments use prefix converters; register the result with `Bot::add_command`.
#[proc_macro_attribute]
pub fn command(attr: TokenStream, item: TokenStream) -> TokenStream {
    let attr2 = proc_macro2::TokenStream::from(attr);
    let func = parse_macro_input!(item as ItemFn);
    let attrs = parse_cmd_attrs(&attr2);
    if let Some(message) = &attrs.localization_error {
        return quote! { compile_error!(#message); #func }.into();
    }
    let max_concurrency_call = max_concurrency_call(
        attrs.max_concurrency,
        attrs.concurrency_per.as_deref(),
        attrs.concurrency_wait,
        None,
    );

    let fn_name = &func.sig.ident;
    let fn_vis = &func.vis;

    let cmd_name = attrs
        .name
        .unwrap_or_else(|| fn_name.to_string().replace('_', "-"));
    let description = attrs
        .description
        .or_else(|| doc_description(&func.attrs))
        .unwrap_or_else(|| format!("The {} command", cmd_name));
    let alias_tokens: Vec<_> = attrs
        .aliases
        .iter()
        .map(|a| quote! { .alias(#a) })
        .collect();
    let hidden = attrs.hidden;
    let check_cooldown = build_check_cooldown(&attrs.check, &attrs.cooldown);
    let error_handler = attrs.error_handler.as_ref().map(|handler| {
        quote! { .error_handler(Arc::new(move |ctx, err| {
            Box::pin(async move {
                #handler(ctx, err).await
            })
        })) }
    });

    let extra_params: Vec<&PatType> = func
        .sig
        .inputs
        .iter()
        .skip(1)
        .filter_map(|a| {
            if let FnArg::Typed(pt) = a {
                Some(pt)
            } else {
                None
            }
        })
        .collect();

    let inner_name = Ident::new(&format!("__{fn_name}_cmd_inner"), Span::call_site());
    let prepare = match prefix_prepare(&extra_params, quote!(#inner_name), quote!()) {
        Ok(prepare) => prepare,
        Err(err) => return err.into_compile_error().into(),
    };
    let mut inner = func.clone();
    inner.sig.ident = inner_name.clone();
    inner.attrs.retain(|a| !a.path().is_ident("command"));
    strip_param_attrs(&mut inner);
    auto_wrap_block(&mut inner.block);

    quote! {
        #[allow(non_snake_case)]
        #inner

        #fn_vis fn #fn_name() -> ::discord::ext::commands::Command {
            ::discord::ext::commands::Command::prepared_builder(#cmd_name, #prepare)
            .description(#description)
            #(#alias_tokens)*
            .hidden(#hidden)
            #check_cooldown
            #error_handler
            #max_concurrency_call
            .build()
        }
    }
    .into()
}

// Static registration choices are deliberately literals, never arbitrary expressions.
fn slash_choices(
    expr: &Expr,
    kind: &str,
) -> syn::Result<(Vec<proc_macro2::TokenStream>, Vec<String>)> {
    let Expr::Array(array) = expr else {
        return Err(syn::Error::new_spanned(
            expr,
            "choices must be an array of literals or (label, value) tuples",
        ));
    };
    if !matches!(kind, "String" | "i64" | "f64") {
        return Err(syn::Error::new_spanned(
            expr,
            "choices require String, i64 or f64",
        ));
    }
    if array.elems.is_empty() || array.elems.len() > 25 {
        return Err(syn::Error::new_spanned(
            expr,
            "choices must contain 1..=25 entries",
        ));
    }
    Ok(array.elems.iter().map(|entry| {
        let (label, value) = match entry {
            Expr::Tuple(tuple) if tuple.elems.len() == 2 => {
                let Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(label), .. }) = &tuple.elems[0] else {
                    return Err(syn::Error::new_spanned(entry, "choice label must be a string literal"));
                };
                (label.value(), &tuple.elems[1])
            }
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(value), .. }) if kind == "String" => (value.value(), entry),
            _ => return Err(syn::Error::new_spanned(entry, "use string literals or (label, value) tuples")),
        };
        if label.is_empty() || label.chars().count() > 100 {
            return Err(syn::Error::new_spanned(entry, "choice label must contain 1..=100 characters"));
        }
        let (negative, literal) = match value {
            Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Neg(_)) => (true, unary.expr.as_ref()),
            _ => (false, value),
        };
        match (kind, literal) {
            ("String", Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. })) if !negative => {
                let text = text.value();
                if text.is_empty() || text.chars().count() > 100 {
                    return Err(syn::Error::new_spanned(value, "choice string must contain 1..=100 characters"));
                }
                Ok((quote!(.string_choice(#label, #text)), label))
            }
            ("i64", Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(number), .. }))
                if matches!(number.suffix(), "" | "i64") => {
                let text = format!("{}{}", if negative { "-" } else { "" }, number.base10_digits());
                let number: i32 = text.parse().map_err(|_| syn::Error::new_spanned(value,
                    "static integer choice must fit i32 (Serenity registration limit); i64 arguments/autocomplete remain supported"))?;
                Ok((quote!(.int_choice(#label, #number)), label))
            }
            ("f64", Expr::Lit(syn::ExprLit { lit: syn::Lit::Float(number), .. }))
                if matches!(number.suffix(), "" | "f64") => {
                let mut number = number.base10_parse::<f64>()?;
                if negative { number = -number; }
                if !number.is_finite() || number.abs() > 9_007_199_254_740_992.0 {
                    return Err(syn::Error::new_spanned(value, "choice number must be finite and within Discord's +/-2^53 range"));
                }
                Ok((quote!(.number_choice(#label, #number)), label))
            }
            _ => Err(syn::Error::new_spanned(value, "choice value literal must match the parameter type (String, i64 or f64)")),
        }
    }).collect::<syn::Result<Vec<_>>>()?
    .into_iter()
    .unzip())
}

// Typed slash parameters. Keep metadata and extraction together for standalone,
// hybrid and cog expansion, so none of those paths can silently drop arguments.
fn slash_params(
    params: &[&PatType],
) -> syn::Result<(Vec<proc_macro2::TokenStream>, Vec<proc_macro2::TokenStream>)> {
    let mut options = Vec::new();
    let mut extracts = Vec::new();
    let mut names = std::collections::HashSet::new();
    for param in params {
        if param.attrs.iter().any(|attr| attr.path().is_ident("flags")) {
            return Err(syn::Error::new_spanned(
                param,
                "#[flags] is only supported in prefix-only commands",
            ));
        }
        let Pat::Ident(pattern) = param.pat.as_ref() else {
            return Err(syn::Error::new_spanned(
                param,
                "slash parameters must be simple identifiers",
            ));
        };
        let ident = &pattern.ident;
        let ty = &param.ty;
        let mut base = ty.as_ref();
        if let Type::Path(path) = base {
            if let Some(segment) = path.path.segments.last() {
                if segment.ident == "Option" {
                    let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
                        return Err(syn::Error::new_spanned(ty, "expected Option<T>"));
                    };
                    let Some(syn::GenericArgument::Type(inner)) = args.args.first() else {
                        return Err(syn::Error::new_spanned(ty, "expected Option<T>"));
                    };
                    base = inner;
                }
            }
        }
        let kind = match base {
            Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string()),
            _ => None,
        }
        .unwrap_or_default();
        // Built-in kinds extract through `SlashArgument` directly. Any
        // other type is a custom (enum) type: it registers as a String
        // option with static choices and converts through `FromStr` —
        // no derive needed, the `#[param(choices = ...)]` list is the
        // single source of truth.
        let builtin = matches!(
            kind.as_str(),
            "String"
                | "i64"
                | "f64"
                | "bool"
                | "User"
                | "Member"
                | "Channel"
                | "PartialChannel"
                | "Role"
                | "Attachment"
        );
        let optional = !std::ptr::eq(base, ty.as_ref());
        let mut name = ident.to_string().trim_start_matches("r#").to_owned();
        let mut description = format!("The {name} argument");
        let mut min = None;
        let mut max = None;
        let mut autocomplete = None;
        let mut choices = None;
        let mut choice_labels: Vec<String> = Vec::new();
        let mut choice_localizations: Vec<(String, String, String)> = Vec::new();
        let mut name_localizations: Vec<(String, String)> = Vec::new();
        let mut description_localizations: Vec<(String, String)> = Vec::new();
        for attr in &param.attrs {
            if attr.path().is_ident("autocomplete") {
                if !matches!(kind.as_str(), "String" | "i64" | "f64") {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "autocomplete requires String, i64 or f64 (optionally Option<T>)",
                    ));
                }
                if autocomplete.is_some() {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "duplicate autocomplete provider",
                    ));
                }
                let syn::Meta::NameValue(value) = &attr.meta else {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "use #[autocomplete = provider]",
                    ));
                };
                let Expr::Path(provider) = &value.value else {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "autocomplete provider must be a function path",
                    ));
                };
                autocomplete = Some(provider.clone());
                continue;
            }
            if !attr.path().is_ident("param") {
                continue;
            }
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("describe") {
                    description = meta.value()?.parse::<syn::LitStr>()?.value();
                } else if meta.path.is_ident("rename") {
                    name = meta.value()?.parse::<syn::LitStr>()?.value();
                } else if meta.path.is_ident("choices") {
                    if choices.is_some() {
                        return Err(meta.error("duplicate choices"));
                    }
                    let expr: Expr = meta.value()?.parse()?;
                    let effective_kind = if builtin { kind.as_str() } else { "String" };
                    let (tokens, labels) = slash_choices(&expr, effective_kind)?;
                    choices = Some(tokens);
                    choice_labels = labels;
                } else if meta.path.is_ident("choice_localizations") {
                    if !choice_localizations.is_empty() {
                        return Err(meta.error("duplicate choice_localizations"));
                    }
                    let text = meta.value()?.parse::<syn::LitStr>()?.value();
                    choice_localizations = parse_choice_localizations(&text)
                        .map_err(|message| meta.error(message))?;
                } else if meta.path.is_ident("min") || meta.path.is_ident("max") {
                    let value: Expr = meta.value()?.parse()?;
                    let text = quote!(#value).to_string().replace([' ', '_'], "");
                    let number: f64 = text.parse().map_err(|_| {
                        syn::Error::new_spanned(&value, "bound must be a numeric literal")
                    })?;
                    if !number.is_finite() {
                        return Err(meta.error("bound must be finite"));
                    }
                    if meta.path.is_ident("min") {
                        min = Some(number);
                    } else {
                        max = Some(number);
                    }
                } else if meta.path.is_ident("name_localizations") {
                    let text = meta.value()?.parse::<syn::LitStr>()?.value();
                    name_localizations = parse_localizations(&text).map_err(|message| meta.error(message))?;
                } else if meta.path.is_ident("description_localizations") {
                    let text = meta.value()?.parse::<syn::LitStr>()?.value();
                    description_localizations =
                    parse_localizations(&text).map_err(|message| meta.error(message))?;
                } else {
                    return Err(meta.error(
                        "expected describe, rename, min, max, choices, choice_localizations, name_localizations or description_localizations",
                    ));
                }
                Ok(())
            })?;
        }
        if name.is_empty()
            || name.chars().count() > 32
            || !name
                .chars()
                .all(|ch| ch == '-' || ch == '_' || ch.is_alphanumeric() && !ch.is_uppercase())
        {
            return Err(syn::Error::new_spanned(
                param,
                "invalid Discord option name",
            ));
        }
        if !names.insert(name.clone()) {
            return Err(syn::Error::new_spanned(
                param,
                "duplicate slash option name",
            ));
        }
        if description.is_empty() || description.chars().count() > 100 {
            return Err(syn::Error::new_spanned(
                param,
                "option description must contain 1..=100 characters",
            ));
        }
        if min.is_some() || max.is_some() {
            if !matches!(kind.as_str(), "String" | "i64" | "f64") {
                return Err(syn::Error::new_spanned(
                    param,
                    "min/max require String, i64 or f64",
                ));
            }
            for bound in min.iter().chain(max.iter()) {
                if kind == "String" && (bound.fract() != 0.0 || *bound < 0.0 || *bound > 6000.0)
                    || kind == "i64"
                        && (bound.fract() != 0.0 || bound.abs() > 9_007_199_254_740_992.0)
                    || kind == "f64" && bound.abs() > 9_007_199_254_740_992.0
                {
                    return Err(syn::Error::new_spanned(
                        param,
                        "bound is outside the supported Discord range",
                    ));
                }
            }
            if kind == "String" && max == Some(0.0)
                || min.zip(max).is_some_and(|(min, max)| min > max)
            {
                return Err(syn::Error::new_spanned(param, "invalid min/max range"));
            }
        }
        if choices.is_some() && autocomplete.is_some() {
            return Err(syn::Error::new_spanned(
                param,
                "choices and autocomplete cannot be combined on the same parameter",
            ));
        }
        for (label, _, _) in &choice_localizations {
            if !choice_labels.iter().any(|known| known == label) {
                return Err(syn::Error::new_spanned(
                    param,
                    format!("choice_localizations refers to unknown choice \"{label}\""),
                ));
            }
        }
        let choices = choices.unwrap_or_default();
        let choice_localized = choice_localizations
            .iter()
            .map(|(label, locale, text)| quote!(.choice_localized(#label, #locale, #text)));
        let min = min.map(|value| quote!(.min(#value)));
        let max = max.map(|value| quote!(.max(#value)));
        let autocomplete = autocomplete.map(|provider| quote!(
            .autocomplete(::std::sync::Arc::new(|ctx, partial| Box::pin(async move {
                ::discord::app_commands::IntoAutocompleteChoices::into_autocomplete_choices(#provider(ctx, partial).await)
            })))
        ));
        let name_localized = name_localizations
            .iter()
            .map(|(locale, text)| quote!(.name_localized(#locale, #text)));
        let description_localized = description_localizations
            .iter()
            .map(|(locale, text)| quote!(.description_localized(#locale, #text)));
        if builtin {
            options.push(quote!(.option(::discord::app_commands::SlashParameter::new::<#ty>(#name, #description) #min #max #(#choices)* #(#choice_localized)* #autocomplete #(#name_localized)* #(#description_localized)*)));
            extracts.push(quote!(let #ident: #ty = <#ty as ::discord::app_commands::SlashArgument>::extract(&ctx, #name)?;));
        } else {
            if choices.is_empty() {
                return Err(syn::Error::new_spanned(
                    ty,
                    "custom slash argument types need #[param(choices = [...])] with string values, plus a std::str::FromStr impl for the type",
                ));
            }
            if min.is_some() || max.is_some() || autocomplete.is_some() {
                return Err(syn::Error::new_spanned(
                    param,
                    "min, max and autocomplete are not supported on custom slash argument types",
                ));
            }
            let register_ty = if optional {
                quote!(Option<String>)
            } else {
                quote!(String)
            };
            options.push(quote!(.option(::discord::app_commands::SlashParameter::new::<#register_ty>(#name, #description) #(#choices)* #(#choice_localized)* #(#name_localized)* #(#description_localized)*)));
            let convert_error = quote!(::discord::error::ConversionError::ParseFailed {
                input: __raw.clone(),
                target_type: "slash argument",
                reason: "registered choice could not be converted (check the FromStr impl)".into(),
            });
            if optional {
                extracts.push(quote!(
                    let #ident: #ty = match <Option<String> as ::discord::app_commands::SlashArgument>::extract(&ctx, #name)? {
                        ::std::option::Option::Some(__raw) => ::std::option::Option::Some(
                            <#base as ::std::str::FromStr>::from_str(&__raw)
                                .map_err(|_| -> ::discord::error::Error { #convert_error.into() })?,
                        ),
                        ::std::option::Option::None => ::std::option::Option::None,
                    };
                ));
            } else {
                extracts.push(quote!(
                    let #ident: #ty = {
                        let __raw = <String as ::discord::app_commands::SlashArgument>::extract(&ctx, #name)?;
                        <#ty as ::std::str::FromStr>::from_str(&__raw)
                            .map_err(|_| -> ::discord::error::Error { #convert_error.into() })?
                    };
                ));
            }
        }
    }
    Ok((options, extracts))
}

fn strip_param_attrs(func: &mut ItemFn) {
    for arg in &mut func.sig.inputs {
        if let FnArg::Typed(arg) = arg {
            arg.attrs.retain(|attr| {
                !attr.path().is_ident("param")
                    && !attr.path().is_ident("rest")
                    && !attr.path().is_ident("flags")
                    && !attr.path().is_ident("autocomplete")
            });
        }
    }
}

// ── #[slash] ─────────────────────────────────────────────────────────────────

/// Define a slash-command constructor with typed options and optional `#[param]` metadata.
/// Register the result with `Bot::add_slash` or a slash-command group.
///
/// `default_member_permissions = "MANAGE_GUILD"` (or a `|`-joined list)
/// sets Discord's picker visibility for the command; it is not a runtime
/// permission check. Unknown permission names are a compile error.
#[proc_macro_attribute]
pub fn slash(attr: TokenStream, item: TokenStream) -> TokenStream {
    let attr2 = proc_macro2::TokenStream::from(attr);
    let func = parse_macro_input!(item as ItemFn);
    let attrs = parse_cmd_attrs(&attr2);
    if let Some(message) = &attrs.localization_error {
        return quote! { compile_error!(#message); #func }.into();
    }

    let fn_name = &func.sig.ident;
    let fn_vis = &func.vis;

    let cmd_name = attrs
        .name
        .unwrap_or_else(|| fn_name.to_string().replace('_', "-"));
    let description = attrs
        .description
        .or_else(|| doc_description(&func.attrs))
        .unwrap_or_else(|| format!("The {} command", cmd_name));
    let guild_only_check = if attrs.guild_only {
        quote! { .check(::discord::app_commands::checks::prelude::guild_only()) }
    } else {
        quote! {}
    };
    let app_checks = build_app_checks(&attrs.check, &attrs.app_check);
    let availability_call = availability_call(&attrs.contexts, &attrs.installation_types);
    let default_member_permissions_call =
        default_member_permissions_call(&attrs.default_member_permissions);
    let localizations_call = {
        let name_pairs = attrs
            .name_localizations
            .iter()
            .map(|(locale, text)| quote!((#locale.to_string(), #text.to_string())));
        let description_pairs = attrs
            .description_localizations
            .iter()
            .map(|(locale, text)| quote!((#locale.to_string(), #text.to_string())));
        quote!(.localizations(::std::vec![#(#name_pairs),*], ::std::vec![#(#description_pairs),*]))
    };
    let max_concurrency_call = max_concurrency_call(
        attrs.max_concurrency,
        attrs.concurrency_per.as_deref(),
        attrs.concurrency_wait,
        None,
    );

    let cooldown = attrs.cooldown.as_ref().map(|spec| {
        quote! {
            .cooldown(::discord::ext::commands::Cooldown::parse(#spec)
                .expect("invalid cooldown specification"))
        }
    });
    let error_handler = attrs.error_handler.as_ref().map(|handler| {
        quote! { .error_handler(Arc::new(move |ctx, err| {
            Box::pin(async move {
                #handler(ctx, err).await
            })
        })) }
    });

    let params: Vec<_> = func
        .sig
        .inputs
        .iter()
        .skip(1)
        .filter_map(|arg| match arg {
            FnArg::Typed(arg) => Some(arg),
            _ => None,
        })
        .collect();
    let (options, extracts) = match slash_params(&params) {
        Ok(params) => params,
        Err(err) => return err.into_compile_error().into(),
    };
    let names: Vec<_> = params
        .iter()
        .map(|arg| match arg.pat.as_ref() {
            Pat::Ident(pat) => &pat.ident,
            _ => unreachable!(),
        })
        .collect();
    let inner_name = Ident::new(&format!("__{fn_name}_slash_inner"), Span::call_site());
    let mut inner = func.clone();
    inner.sig.ident = inner_name.clone();
    inner.attrs.retain(|a| !a.path().is_ident("slash"));
    strip_param_attrs(&mut inner);
    auto_wrap_block(&mut inner.block);

    quote! {
        #[allow(non_snake_case)]
        #inner

        #fn_vis fn #fn_name() -> ::discord::app_commands::SlashCommand {
            use ::discord::app_commands::SlashCommand;
            use std::sync::Arc;

            SlashCommand::builder(
                #cmd_name,
                #description,
                Arc::new(|ctx: ::discord::prelude::Context| {
                    Box::pin(async move {
                        #(#extracts)*
                        #inner_name(ctx, #(#names),*).await
                    })
                }),
            )
            #(#options)*
            #guild_only_check
            #app_checks
            #cooldown
            #error_handler
            #localizations_call
            #availability_call
            #default_member_permissions_call
            #max_concurrency_call
            .build()
        }
    }
    .into()
}

/// Define a user or message context-menu constructor.
#[proc_macro_attribute]
pub fn context_menu(attr: TokenStream, item: TokenStream) -> TokenStream {
    let mut func = parse_macro_input!(item as ItemFn);
    let mut name = None;
    let mut kind = None;
    let mut menu_availability = CmdAttrs::default();
    let mut name_localizations: Vec<(String, String)> = Vec::new();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") && name.is_none() {
            name = Some(meta.value()?.parse::<syn::LitStr>()?);
        } else if meta.path.is_ident("kind") && kind.is_none() {
            let value: Ident = meta.value()?.parse()?;
            kind = Some(match value.to_string().as_str() {
                "user" => quote!(User),
                "message" => quote!(Message),
                _ => return Err(syn::Error::new_spanned(value, "expected user or message")),
            });
        } else if meta.path.is_ident("contexts") || meta.path.is_ident("installation_types") {
            let expr: Expr = meta.value()?.parse()?;
            let key = &meta.path;
            let parsed = parse_cmd_attrs(&quote!(#key = #expr));
            if let Some(error) = parsed.localization_error {
                return Err(meta.error(error));
            }
            if parsed.contexts.is_some() {
                menu_availability.contexts = parsed.contexts;
            }
            if parsed.installation_types.is_some() {
                menu_availability.installation_types = parsed.installation_types;
            }
        } else if meta.path.is_ident("name_localizations") {
            let text = meta.value()?.parse::<syn::LitStr>()?.value();
            name_localizations =
                parse_localizations(&text).map_err(|message| meta.error(message))?;
        } else {
            return Err(meta.error("expected name, kind or name_localizations"));
        }
        Ok(())
    });
    parse_macro_input!(attr with parser);
    let (Some(name), Some(kind)) = (name, kind) else {
        return syn::Error::new_spanned(&func.sig, "context_menu requires name and kind")
            .into_compile_error()
            .into();
    };
    if !(1..=32).contains(&name.value().chars().count())
        || func.sig.asyncness.is_none()
        || func.sig.inputs.len() != 1
    {
        return syn::Error::new_spanned(
            &func.sig,
            "context_menu expects an async fn(Context) and a 1–32 character name",
        )
        .into_compile_error()
        .into();
    }
    let name_localized_calls: Vec<_> = name_localizations
        .iter()
        .map(|(locale, text)| quote!(.name_localized(#locale, #text)))
        .collect();
    let availability_call = availability_call(
        &menu_availability.contexts,
        &menu_availability.installation_types,
    );
    let constructor = func.sig.ident.clone();
    let vis = func.vis.clone();
    let inner = quote::format_ident!("__{}_context_menu", constructor);
    func.sig.ident = inner.clone();
    func.vis = syn::Visibility::Inherited;
    auto_wrap_block(&mut func.block);
    quote! {
        #func
        #vis fn #constructor() -> ::discord::app_commands::ContextMenuCommand {
            ::discord::app_commands::ContextMenuCommand::new(
                #name, ::discord::app_commands::ContextMenuKind::#kind,
                ::std::sync::Arc::new(|ctx| Box::pin(#inner(ctx))),
            )
            #(#name_localized_calls)*
            #availability_call
        }
    }
    .into()
}

// ── #[hybrid] ────────────────────────────────────────────────────────────────
// Generates BOTH a prefix Command AND a SlashCommand with the same callback.

/// Define prefix and slash constructors from one handler (`name()` and `name_slash()`).
/// Register both through the bot to share their cooldown and concurrency limits.
/// `default_member_permissions = "MANAGE_GUILD"` controls slash picker
/// visibility only; it does not replace runtime permission checks.
#[proc_macro_attribute]
pub fn hybrid(attr: TokenStream, item: TokenStream) -> TokenStream {
    let attr2 = proc_macro2::TokenStream::from(attr);
    let func = parse_macro_input!(item as ItemFn);
    let attrs = parse_cmd_attrs(&attr2);
    if let Some(message) = &attrs.localization_error {
        return quote! { compile_error!(#message); #func }.into();
    }

    let fn_name = &func.sig.ident;
    let fn_vis = &func.vis;

    let cmd_name = attrs
        .name
        .unwrap_or_else(|| fn_name.to_string().replace('_', "-"));
    let description = attrs
        .description
        .or_else(|| doc_description(&func.attrs))
        .unwrap_or_else(|| format!("The {} command", cmd_name));
    let alias_tokens: Vec<_> = attrs
        .aliases
        .iter()
        .map(|a| quote! { .alias(#a) })
        .collect();
    let hidden = attrs.hidden;
    let hybrid_key = quote!(concat!(module_path!(), "::", stringify!(#fn_name)));
    let check_cooldown =
        build_check_cooldown_with_key(&attrs.check, &attrs.cooldown, Some(&hybrid_key));
    let error_handler = attrs.error_handler.as_ref().map(|handler| {
        quote! { .error_handler(Arc::new(move |ctx, err| {
            Box::pin(async move {
                #handler(ctx, err).await
            })
        })) }
    });
    let guild_only_check = if attrs.guild_only {
        quote! { .check(::discord::app_commands::checks::prelude::guild_only()) }
    } else {
        quote! {}
    };
    let app_checks = build_app_checks(&attrs.check, &attrs.app_check);
    let availability_call = availability_call(&attrs.contexts, &attrs.installation_types);
    let default_member_permissions_call =
        default_member_permissions_call(&attrs.default_member_permissions);
    let localizations_call = {
        let name_pairs = attrs
            .name_localizations
            .iter()
            .map(|(locale, text)| quote!((#locale.to_string(), #text.to_string())));
        let description_pairs = attrs
            .description_localizations
            .iter()
            .map(|(locale, text)| quote!((#locale.to_string(), #text.to_string())));
        quote!(.localizations(::std::vec![#(#name_pairs),*], ::std::vec![#(#description_pairs),*]))
    };
    let max_concurrency_call = max_concurrency_call(
        attrs.max_concurrency,
        attrs.concurrency_per.as_deref(),
        attrs.concurrency_wait,
        Some(&hybrid_key),
    );

    let cooldown = build_check_cooldown_with_key(&None, &attrs.cooldown, Some(&hybrid_key));

    let extra_params: Vec<&PatType> = func
        .sig
        .inputs
        .iter()
        .skip(1)
        .filter_map(|a| {
            if let FnArg::Typed(pt) = a {
                Some(pt)
            } else {
                None
            }
        })
        .collect();

    let (options, extracts) = match slash_params(&extra_params) {
        Ok(params) => params,
        Err(err) => return err.into_compile_error().into(),
    };

    // Public function name for the slash command variant
    let slash_fn_name = Ident::new(&format!("{fn_name}_slash"), Span::call_site());

    // Generate a single async function that can be used for both
    let shared_inner_name = Ident::new(&format!("__{fn_name}_hybrid_shared"), Span::call_site());
    let prepare = match prefix_prepare(&extra_params, quote!(#shared_inner_name), quote!()) {
        Ok(prepare) => prepare,
        Err(err) => return err.into_compile_error().into(),
    };
    let extra_names: Vec<_> = extra_params
        .iter()
        .filter_map(|arg| match arg.pat.as_ref() {
            Pat::Ident(pat) => Some(&pat.ident),
            _ => None,
        })
        .collect();
    let mut shared_inner = func.clone();
    shared_inner.sig.ident = shared_inner_name.clone();
    shared_inner.attrs.retain(|a| !a.path().is_ident("hybrid"));
    strip_param_attrs(&mut shared_inner);
    auto_wrap_block(&mut shared_inner.block);

    quote! {
        #[allow(non_snake_case)]
        #shared_inner

        // Prefix command variant
        #fn_vis fn #fn_name() -> ::discord::ext::commands::Command {
            ::discord::ext::commands::Command::prepared_builder(#cmd_name, #prepare)
            .description(#description)
            #(#alias_tokens)*
            .hidden(#hidden)
            #check_cooldown
            #error_handler
            #max_concurrency_call
            .build()
        }

        // Slash command variant - accessible as <fn_name>_slash()
        #fn_vis fn #slash_fn_name() -> ::discord::app_commands::SlashCommand {
            use ::discord::app_commands::SlashCommand;
            use std::sync::Arc;

            SlashCommand::builder(
                #cmd_name,
                #description,
                Arc::new(|ctx: ::discord::prelude::Context| {
                    Box::pin(async move {
                        #(#extracts)*
                        #shared_inner_name(ctx, #(#extra_names),*).await
                    })
                }),
            )
            #(#options)*
            #guild_only_check
            #app_checks
            #cooldown
            #error_handler
            #localizations_call
            #availability_call
            #default_member_permissions_call
            #max_concurrency_call
            .build()
        }
    }
    .into()
}

// ── #[cog] ───────────────────────────────────────────────────────────────────
// On struct: marker (pass-through).
// On impl: generates Cog trait implementation (merges old #[cog_impl]).

/// Turn an impl block into a cog bundling commands, listeners, state, and lifecycle hooks.
/// Use `group = "name"` to collect its prefix, hybrid and slash commands in matching groups, then call `Bot::add_cog`.
#[proc_macro_attribute]
pub fn cog(attr: TokenStream, item: TokenStream) -> TokenStream {
    let mut group = None;
    for meta in match attr_metas(attr.into()) {
        Ok(metas) => metas,
        Err(error) => return error.into_compile_error().into(),
    } {
        match meta_string_named(&meta, "group") {
            Some(name) if group.is_none() => group = Some(name),
            _ => {
                return syn::Error::new_spanned(meta, "expected a single group = \"name\" option")
                    .into_compile_error()
                    .into()
            }
        }
    }
    if let Ok(input) = syn::parse::<ItemImpl>(item.clone()) {
        return cog_impl_logic(input, group.as_deref()).into();
    }
    if group.is_some() {
        return syn::Error::new(
            Span::call_site(),
            "put the cog group option on the impl block",
        )
        .into_compile_error()
        .into();
    }
    item
}

// Shared gateway signature mapping for standalone handlers and cog listeners.
// The full signatures mirror EventHandler. Short forms project the cached
// objects used by discord.py; a cache miss skips that callback, not the event.
#[derive(Clone)]
struct EventSpec {
    method: Ident,
    params: Vec<proc_macro2::TokenStream>,
    args: Vec<proc_macro2::TokenStream>,
    projection: proc_macro2::TokenStream,
}

fn event_spec(name: &str, arity: usize, span: Span) -> syn::Result<EventSpec> {
    let (method, params, args, projection): (&str, Vec<_>, Vec<_>, _) = match name {
        "on_ready" => (
            "ready",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(ready: ::discord::model::Ready),
            ],
            if arity == 1 {
                vec![quote!(ctx)]
            } else {
                vec![quote!(ctx), quote!(ready)]
            },
            quote!(),
        ),
        "on_message" => (
            "message",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(message: ::discord::model::Message),
            ],
            vec![quote!(ctx), quote!(message)],
            quote!(),
        ),
        "on_message_edit" => (
            "message_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::Message>),
                quote!(new: Option<::discord::model::Message>),
                quote!(event: ::discord::model::MessageUpdateEvent),
            ],
            if arity == 3 {
                vec![quote!(ctx), quote!(old), quote!(new)]
            } else {
                vec![quote!(ctx), quote!(old), quote!(new), quote!(event)]
            },
            if arity == 3 {
                quote!(let Some(new) = new else { return; };)
            } else {
                quote!()
            },
        ),
        "on_message_delete" => (
            "message_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(channel_id: ::discord::model::ChannelId),
                quote!(message_id: ::discord::model::MessageId),
                quote!(guild_id: Option<::discord::model::GuildId>),
            ],
            if arity == 3 {
                vec![quote!(ctx), quote!(channel_id), quote!(message_id)]
            } else {
                vec![
                    quote!(ctx),
                    quote!(channel_id),
                    quote!(message_id),
                    quote!(guild_id),
                ]
            },
            quote!(),
        ),
        "on_member_join" => (
            "guild_member_addition",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(member: ::discord::model::Member),
            ],
            vec![quote!(ctx), quote!(member)],
            quote!(),
        ),
        "on_member_remove" => (
            "guild_member_removal",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(user: ::discord::model::User),
                quote!(member: Option<::discord::model::Member>),
            ],
            match arity {
                2 => vec![quote!(ctx), quote!(member)],
                3 => vec![quote!(ctx), quote!(guild_id), quote!(user)],
                _ => vec![quote!(ctx), quote!(guild_id), quote!(user), quote!(member)],
            },
            if arity == 2 {
                quote!(let Some(member) = member else { return; };)
            } else {
                quote!()
            },
        ),
        "on_member_update" => (
            "guild_member_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::Member>),
                quote!(new: Option<::discord::model::Member>),
                quote!(event: ::discord::model::GuildMemberUpdateEvent),
            ],
            if arity == 3 {
                vec![quote!(ctx), quote!(old), quote!(new)]
            } else {
                vec![quote!(ctx), quote!(old), quote!(new), quote!(event)]
            },
            if arity == 3 {
                quote!(let (Some(old), Some(new)) = (old, new) else { return; };)
            } else {
                quote!()
            },
        ),
        "on_reaction_add" | "on_reaction_remove" => (
            if name == "on_reaction_add" {
                "reaction_add"
            } else {
                "reaction_remove"
            },
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(reaction: ::discord::model::Reaction),
            ],
            vec![quote!(ctx), quote!(reaction)],
            quote!(),
        ),
        "on_guild_join" => (
            "guild_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild: ::discord::model::Guild),
                quote!(is_new: Option<bool>),
            ],
            if arity == 2 {
                vec![quote!(ctx), quote!(guild)]
            } else {
                vec![quote!(ctx), quote!(guild), quote!(is_new)]
            },
            quote!(),
        ),
        "on_guild_remove" => (
            "guild_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(incomplete: ::discord::model::UnavailableGuild),
                quote!(full: Option<::discord::model::Guild>),
            ],
            if arity == 2 {
                vec![quote!(ctx), quote!(full)]
            } else {
                vec![quote!(ctx), quote!(incomplete), quote!(full)]
            },
            if arity == 2 {
                quote!(let Some(full) = full else { return; };)
            } else {
                quote!()
            },
        ),
        "on_voice_state_update" => (
            "voice_state_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::VoiceState>),
                quote!(new: ::discord::model::VoiceState),
            ],
            if arity == 4 {
                vec![quote!(ctx), quote!(member), quote!(old), quote!(new)]
            } else {
                vec![quote!(ctx), quote!(old), quote!(new)]
            },
            if arity == 4 {
                quote!(let member = new.member.clone().or_else(|| {
                    new.guild_id.and_then(|guild| ctx.cache.guild(guild)
                        .and_then(|guild| guild.members.get(&new.user_id).cloned()))
                });)
            } else {
                quote!()
            },
        ),
        "on_auto_moderation_rule_create" => (
            "auto_moderation_rule_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(rule: ::discord::model::AutoModRule),
            ],
            vec![quote!(ctx), quote!(rule)],
            quote!(),
        ),
        "on_auto_moderation_rule_update" => (
            "auto_moderation_rule_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(rule: ::discord::model::AutoModRule),
            ],
            vec![quote!(ctx), quote!(rule)],
            quote!(),
        ),
        "on_auto_moderation_rule_delete" => (
            "auto_moderation_rule_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(rule: ::discord::model::AutoModRule),
            ],
            vec![quote!(ctx), quote!(rule)],
            quote!(),
        ),
        "on_auto_moderation_action_execution" => (
            "auto_moderation_action_execution",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(execution: ::discord::model::AutoModActionExecution),
            ],
            vec![quote!(ctx), quote!(execution)],
            quote!(),
        ),
        "on_thread_create" => (
            "thread_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(thread: ::discord::model::GuildChannel),
            ],
            vec![quote!(ctx), quote!(thread)],
            quote!(),
        ),
        "on_thread_delete" => (
            "thread_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(thread: ::discord::model::PartialGuildChannel),
                quote!(full: Option<::discord::model::GuildChannel>),
            ],
            if arity == 2 {
                vec![quote!(ctx), quote!(full)]
            } else {
                vec![quote!(ctx), quote!(thread), quote!(full)]
            },
            if arity == 2 {
                quote!(let Some(full) = full else { return; };)
            } else {
                quote!()
            },
        ),
        "on_guild_role_create" => (
            "guild_role_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(role: ::discord::model::Role),
            ],
            vec![quote!(ctx), quote!(role)],
            quote!(),
        ),
        "on_guild_role_delete" => (
            "guild_role_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(role_id: ::discord::model::RoleId),
                quote!(role: Option<::discord::model::Role>),
            ],
            if arity == 2 {
                vec![quote!(ctx), quote!(role)]
            } else {
                vec![quote!(ctx), quote!(guild_id), quote!(role_id), quote!(role)]
            },
            if arity == 2 {
                quote!(let Some(role) = role else { return; };)
            } else {
                quote!()
            },
        ),
        "on_invite_create" => (
            "invite_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(invite: ::discord::model::InviteCreateEvent),
            ],
            vec![quote!(ctx), quote!(invite)],
            quote!(),
        ),
        "on_invite_delete" => (
            "invite_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(invite: ::discord::model::InviteDeleteEvent),
            ],
            vec![quote!(ctx), quote!(invite)],
            quote!(),
        ),
        "on_resume" => (
            "resume",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::ResumedEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_cache_ready" => (
            "cache_ready",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guilds: Vec<::discord::model::GuildId>),
            ],
            vec![quote!(ctx), quote!(guilds)],
            quote!(),
        ),
        "on_shards_ready" => (
            "shards_ready",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(total_shards: u32),
            ],
            vec![quote!(ctx), quote!(total_shards)],
            quote!(),
        ),
        "on_shard_stage_update" => (
            "shard_stage_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::ShardStageUpdateEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_raw_event" => (
            "raw_event",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::GatewayEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_channel_create" => (
            "channel_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(channel: ::discord::model::GuildChannel),
            ],
            vec![quote!(ctx), quote!(channel)],
            quote!(),
        ),
        "on_category_create" => (
            "category_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(category: ::discord::model::GuildChannel),
            ],
            vec![quote!(ctx), quote!(category)],
            quote!(),
        ),
        "on_category_delete" => (
            "category_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(category: ::discord::model::GuildChannel),
            ],
            vec![quote!(ctx), quote!(category)],
            quote!(),
        ),
        "on_channel_delete" => (
            "channel_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(channel: ::discord::model::GuildChannel),
                quote!(messages: Option<Vec<::discord::model::Message>>),
            ],
            vec![quote!(ctx), quote!(channel), quote!(messages)],
            quote!(),
        ),
        "on_channel_update" => (
            "channel_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::GuildChannel>),
                quote!(new: ::discord::model::GuildChannel),
            ],
            vec![quote!(ctx), quote!(old), quote!(new)],
            quote!(),
        ),
        "on_channel_pins_update" => (
            "channel_pins_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(pin: ::discord::model::ChannelPinsUpdateEvent),
            ],
            vec![quote!(ctx), quote!(pin)],
            quote!(),
        ),
        "on_guild_update" => (
            "guild_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::Guild>),
                quote!(new: ::discord::model::PartialGuild),
            ],
            vec![quote!(ctx), quote!(old), quote!(new)],
            quote!(),
        ),
        "on_guild_ban_addition" => (
            "guild_ban_addition",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(banned_user: ::discord::model::User),
            ],
            vec![quote!(ctx), quote!(guild_id), quote!(banned_user)],
            quote!(),
        ),
        "on_guild_ban_removal" => (
            "guild_ban_removal",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(unbanned_user: ::discord::model::User),
            ],
            vec![quote!(ctx), quote!(guild_id), quote!(unbanned_user)],
            quote!(),
        ),
        "on_guild_emojis_update" => (
            "guild_emojis_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(current_state: ::std::collections::HashMap<::discord::model::EmojiId, ::discord::model::Emoji>),
            ],
            vec![quote!(ctx), quote!(guild_id), quote!(current_state)],
            quote!(),
        ),
        "on_guild_stickers_update" => (
            "guild_stickers_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(current_state: ::std::collections::HashMap<::discord::model::StickerId, ::discord::model::Sticker>),
            ],
            vec![quote!(ctx), quote!(guild_id), quote!(current_state)],
            quote!(),
        ),
        "on_guild_integrations_update" => (
            "guild_integrations_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
            ],
            vec![quote!(ctx), quote!(guild_id)],
            quote!(),
        ),
        "on_guild_members_chunk" => (
            "guild_members_chunk",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(chunk: ::discord::model::GuildMembersChunkEvent),
            ],
            vec![quote!(ctx), quote!(chunk)],
            quote!(),
        ),
        "on_guild_role_update" => (
            "guild_role_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::Role>),
                quote!(new: ::discord::model::Role),
            ],
            vec![quote!(ctx), quote!(old), quote!(new)],
            quote!(),
        ),
        "on_guild_audit_log_entry_create" => (
            "guild_audit_log_entry_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(entry: ::discord::model::AuditLogEntry),
                quote!(guild_id: ::discord::model::GuildId),
            ],
            vec![quote!(ctx), quote!(entry), quote!(guild_id)],
            quote!(),
        ),
        "on_integration_create" => (
            "integration_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(integration: ::discord::model::Integration),
            ],
            vec![quote!(ctx), quote!(integration)],
            quote!(),
        ),
        "on_integration_update" => (
            "integration_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(integration: ::discord::model::Integration),
            ],
            vec![quote!(ctx), quote!(integration)],
            quote!(),
        ),
        "on_integration_delete" => (
            "integration_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(integration_id: ::discord::model::IntegrationId),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(application_id: Option<::discord::model::ApplicationId>),
            ],
            vec![
                quote!(ctx),
                quote!(integration_id),
                quote!(guild_id),
                quote!(application_id),
            ],
            quote!(),
        ),
        "on_webhook_update" => (
            "webhook_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(guild_id: ::discord::model::GuildId),
                quote!(belongs_to_channel_id: ::discord::model::ChannelId),
            ],
            vec![quote!(ctx), quote!(guild_id), quote!(belongs_to_channel_id)],
            quote!(),
        ),
        "on_presence_update" => (
            "presence_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(new_data: ::discord::model::Presence),
            ],
            vec![quote!(ctx), quote!(new_data)],
            quote!(),
        ),
        "on_presence_replace" => (
            "presence_replace",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(presences: Vec<::discord::model::Presence>),
            ],
            vec![quote!(ctx), quote!(presences)],
            quote!(),
        ),
        "on_typing_start" => (
            "typing_start",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::TypingStartEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_user_update" => (
            "user_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::CurrentUser>),
                quote!(new: ::discord::model::CurrentUser),
            ],
            vec![quote!(ctx), quote!(old), quote!(new)],
            quote!(),
        ),
        "on_message_delete_bulk" => (
            "message_delete_bulk",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(channel_id: ::discord::model::ChannelId),
                quote!(multiple_deleted_messages_ids: Vec<::discord::model::MessageId>),
                quote!(guild_id: Option<::discord::model::GuildId>),
            ],
            vec![
                quote!(ctx),
                quote!(channel_id),
                quote!(multiple_deleted_messages_ids),
                quote!(guild_id),
            ],
            quote!(),
        ),
        "on_reaction_remove_all" => (
            "reaction_remove_all",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(channel_id: ::discord::model::ChannelId),
                quote!(removed_from_message_id: ::discord::model::MessageId),
            ],
            vec![
                quote!(ctx),
                quote!(channel_id),
                quote!(removed_from_message_id),
            ],
            quote!(),
        ),
        "on_reaction_remove_emoji" => (
            "reaction_remove_emoji",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(removed_reactions: ::discord::model::Reaction),
            ],
            vec![quote!(ctx), quote!(removed_reactions)],
            quote!(),
        ),
        "on_poll_vote_add" => (
            "poll_vote_add",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::MessagePollVoteAddEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_poll_vote_remove" => (
            "poll_vote_remove",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::MessagePollVoteRemoveEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_command_permissions_update" => (
            "command_permissions_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(permission: ::discord::model::CommandPermissions),
            ],
            vec![quote!(ctx), quote!(permission)],
            quote!(),
        ),
        "on_thread_update" => (
            "thread_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<::discord::model::GuildChannel>),
                quote!(new: ::discord::model::GuildChannel),
            ],
            vec![quote!(ctx), quote!(old), quote!(new)],
            quote!(),
        ),
        "on_thread_list_sync" => (
            "thread_list_sync",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(thread_list_sync: ::discord::model::ThreadListSyncEvent),
            ],
            vec![quote!(ctx), quote!(thread_list_sync)],
            quote!(),
        ),
        "on_thread_member_update" => (
            "thread_member_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(thread_member: ::discord::model::ThreadMember),
            ],
            vec![quote!(ctx), quote!(thread_member)],
            quote!(),
        ),
        "on_thread_members_update" => (
            "thread_members_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(thread_members_update: ::discord::model::ThreadMembersUpdateEvent),
            ],
            vec![quote!(ctx), quote!(thread_members_update)],
            quote!(),
        ),
        "on_guild_scheduled_event_create" => (
            "guild_scheduled_event_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::ScheduledEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_guild_scheduled_event_update" => (
            "guild_scheduled_event_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::ScheduledEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_guild_scheduled_event_delete" => (
            "guild_scheduled_event_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::ScheduledEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_guild_scheduled_event_user_add" => (
            "guild_scheduled_event_user_add",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(subscribed: ::discord::model::GuildScheduledEventUserAddEvent),
            ],
            vec![quote!(ctx), quote!(subscribed)],
            quote!(),
        ),
        "on_guild_scheduled_event_user_remove" => (
            "guild_scheduled_event_user_remove",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(unsubscribed: ::discord::model::GuildScheduledEventUserRemoveEvent),
            ],
            vec![quote!(ctx), quote!(unsubscribed)],
            quote!(),
        ),
        "on_stage_instance_create" => (
            "stage_instance_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(stage_instance: ::discord::model::StageInstance),
            ],
            vec![quote!(ctx), quote!(stage_instance)],
            quote!(),
        ),
        "on_stage_instance_update" => (
            "stage_instance_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(stage_instance: ::discord::model::StageInstance),
            ],
            vec![quote!(ctx), quote!(stage_instance)],
            quote!(),
        ),
        "on_stage_instance_delete" => (
            "stage_instance_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(stage_instance: ::discord::model::StageInstance),
            ],
            vec![quote!(ctx), quote!(stage_instance)],
            quote!(),
        ),
        "on_soundboard_sounds" => (
            "soundboard_sounds",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::SoundboardSoundsEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_soundboard_sound_create" => (
            "soundboard_sound_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::SoundboardSoundCreateEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_soundboard_sound_update" => (
            "soundboard_sound_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::SoundboardSoundUpdateEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_soundboard_sounds_update" => (
            "soundboard_sounds_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::SoundboardSoundsUpdateEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_soundboard_sound_delete" => (
            "soundboard_sound_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::SoundboardSoundDeleteEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_voice_server_update" => (
            "voice_server_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(event: ::discord::model::VoiceServerUpdateEvent),
            ],
            vec![quote!(ctx), quote!(event)],
            quote!(),
        ),
        "on_voice_channel_status_update" => (
            "voice_channel_status_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(old: Option<String>),
                quote!(status: Option<String>),
                quote!(id: ::discord::model::ChannelId),
                quote!(guild_id: ::discord::model::GuildId),
            ],
            vec![
                quote!(ctx),
                quote!(old),
                quote!(status),
                quote!(id),
                quote!(guild_id),
            ],
            quote!(),
        ),
        "on_entitlement_create" => (
            "entitlement_create",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(entitlement: ::discord::model::Entitlement),
            ],
            vec![quote!(ctx), quote!(entitlement)],
            quote!(),
        ),
        "on_entitlement_update" => (
            "entitlement_update",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(entitlement: ::discord::model::Entitlement),
            ],
            vec![quote!(ctx), quote!(entitlement)],
            quote!(),
        ),
        "on_entitlement_delete" => (
            "entitlement_delete",
            vec![
                quote!(ctx: ::discord::gateway::EventContext),
                quote!(entitlement: ::discord::model::Entitlement),
            ],
            vec![quote!(ctx), quote!(entitlement)],
            quote!(),
        ),
        _ => {
            return Err(syn::Error::new(
                span,
                format!("unsupported gateway event `{name}`"),
            ))
        }
    };
    if arity != args.len() {
        return Err(syn::Error::new(
            span,
            format!(
                "invalid signature for `{name}`: expected {} arguments including EventContext",
                args.len()
            ),
        ));
    }
    Ok(EventSpec {
        method: Ident::new(method, span),
        params,
        args,
        projection,
    })
}

fn event_name(attr: proc_macro2::TokenStream, default: &Ident) -> syn::Result<String> {
    if attr.is_empty() {
        return Ok(default.to_string());
    }
    if let Ok(name) = syn::parse2::<syn::LitStr>(attr.clone()) {
        return Ok(name.value());
    }
    if let Ok(syn::Meta::NameValue(nv)) = syn::parse2::<syn::Meta>(attr) {
        if nv.path.is_ident("name") {
            if let Expr::Lit(ExprLit {
                lit: Lit::Str(name),
                ..
            }) = nv.value
            {
                return Ok(name.value());
            }
        }
    }
    Err(syn::Error::new(
        default.span(),
        "expected an event name string or name = \"on_event\"",
    ))
}

fn callback_result(
    call: proc_macro2::TokenStream,
    output: &syn::ReturnType,
) -> proc_macro2::TokenStream {
    if matches!(output, syn::ReturnType::Default) {
        quote!({ #call; Ok(()) })
    } else {
        quote!(::discord::ext::commands::AutoResult::auto_result(#call))
    }
}

fn event_dispatch(
    spec: EventSpec,
    call: proc_macro2::TokenStream,
    output: &syn::ReturnType,
    name: &str,
) -> proc_macro2::TokenStream {
    let EventSpec {
        method,
        params,
        projection,
        ..
    } = spec;
    let result = callback_result(call, output);
    quote! {
        #[allow(unused_variables)]
        async fn #method(&self, #(#params),*) {
            #projection
            ::discord::gateway::report_event_result(#name, #result);
        }
    }
}

fn standalone_event(attr: TokenStream, item: TokenStream) -> syn::Result<proc_macro2::TokenStream> {
    let mut func = syn::parse::<ItemFn>(item)?;
    if func.sig.asyncness.is_none()
        || func
            .sig
            .inputs
            .iter()
            .any(|arg| matches!(arg, FnArg::Receiver(_)))
    {
        return Err(syn::Error::new_spanned(
            &func.sig,
            "event handlers must be async free functions",
        ));
    }
    if !func.sig.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &func.sig.generics,
            "event handlers cannot be generic",
        ));
    }
    let name = func.sig.ident.clone();
    let event = event_name(attr.into(), &name)?;
    let spec = event_spec(&event, func.sig.inputs.len(), name.span())?;
    let inner = Ident::new(&format!("__{name}_event_inner"), name.span());
    let args = &spec.args;
    let dispatch = event_dispatch(
        spec.clone(),
        quote!(#inner(#(#args),*).await),
        &func.sig.output,
        &event,
    );
    let vis = &func.vis;
    let cfg: Vec<_> = func
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr"))
        .collect();
    let constructor = quote! {
        #(#cfg)*
        #vis fn #name() -> impl ::discord::gateway::EventHandler {
            struct __Handler;
            #[::discord::prelude::async_trait]
            impl ::discord::gateway::EventHandler for __Handler { #dispatch }
            __Handler
        }
    };
    func.sig.ident = inner;
    Ok(quote!(#func #constructor))
}

fn cog_error_handler(attrs: &CmdAttrs, input: &ItemImpl) -> proc_macro2::TokenStream {
    let Some(handler) = &attrs.error_handler else {
        return quote!();
    };
    let method = if let Expr::Path(path) = handler {
        let candidate = &path.path.segments.last().unwrap().ident;
        if path.qself.is_none()
            && (path.path.segments.len() == 1
                || path.path.segments.first().unwrap().ident == "Self")
        {
            input.items.iter().find_map(|item| match item {
                ImplItem::Fn(method)
                    if method.sig.ident == *candidate && method.sig.receiver().is_some() =>
                {
                    Some(method)
                }
                _ => None,
            })
        } else {
            None
        }
    } else {
        None
    };
    let call = if let Some(method) = method {
        let name = &method.sig.ident;
        let ctx = adapt_method_arg(method, 1, quote!(ctx), false);
        let err = adapt_method_arg(method, 2, quote!(err), false);
        callback_result(quote!(__cog.#name(#ctx, #err).await), &method.sig.output)
    } else {
        quote!(#handler(ctx, err).await)
    };
    quote! {
        .error_handler({
            let __cog = __self_arc.clone();
            ::std::sync::Arc::new(move |ctx, err| {
                let __cog = __cog.clone();
                Box::pin(async move { #call })
            })
        })
    }
}

fn adapt_method_arg(
    method: &syn::ImplItemFn,
    index: usize,
    arg: proc_macro2::TokenStream,
    source_is_ref: bool,
) -> proc_macro2::TokenStream {
    let expects_ref = matches!(
        method.sig.inputs.iter().nth(index),
        Some(FnArg::Typed(arg)) if matches!(arg.ty.as_ref(), Type::Reference(_))
    );
    match (expects_ref, source_is_ref) {
        (true, true) | (false, false) => arg,
        (true, false) => quote!(&#arg),
        (false, true) => quote!(#arg.clone()),
    }
}

fn cog_impl_logic(input: ItemImpl, group: Option<&str>) -> proc_macro2::TokenStream {
    let create_group = group.map(|name| {
        quote! {
            let mut __group = ::discord::app_commands::SlashCommandGroup::new(#name, #name);
        }
    });
    let finish_group = group.map(|_| {
        quote! {
            if __group.commands().next().is_some() {
                bot.add_slash_group(__group)?;
            }
        }
    });
    let create_prefix_group = group.map(|name| {
        quote! {
            let mut __prefix_group = ::discord::ext::commands::CommandGroup::new(#name);
        }
    });
    let finish_prefix_group = group.map(|_| {
        quote! {
            if __prefix_group.commands().next().is_some() {
                bot.add_group(__prefix_group).await?;
            }
        }
    });
    let add_prefix = if group.is_some() {
        quote!(__prefix_group.add_command)
    } else {
        quote!(bot.add_command)
    };
    let prefix_await = if group.is_some() {
        quote!()
    } else {
        quote!(.await?)
    };
    let add_slash = if group.is_some() {
        quote!(__group.add_command)
    } else {
        quote!(bot.add_slash)
    };
    let self_ty = &input.self_ty;
    let (impl_generics, _, where_clause) = input.generics.split_for_impl();
    let mut registrations = Vec::new();
    let mut clean_impl = input.clone();
    let mut trait_hooks = Vec::new();
    let mut builder_hooks = quote!();
    let hook_names = [
        "cog_check",
        "cog_before_invoke",
        "cog_after_invoke",
        "cog_error",
    ];

    if let Some(method) = input.items.iter().find_map(|item| match item {
        ImplItem::Fn(method) if method.sig.ident == "on_unload" => Some(method),
        _ => None,
    }) {
        let call = callback_result(
            quote!(<#self_ty>::on_unload(self).await),
            &method.sig.output,
        );
        trait_hooks.push(quote! {
            fn on_unload(&self) -> ::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::discord::error::Result<()>> + Send + '_>> {
                Box::pin(async move { #call })
            }
        });
    }

    for hook in hook_names {
        let method = input.items.iter().find_map(|item| match item {
            ImplItem::Fn(method)
                if method.sig.ident == hook
                    || (hook == "cog_error"
                        && (method.sig.ident == "__cog_error"
                            || method.attrs.iter().any(|a| a.path().is_ident("on_error")))) =>
            {
                Some(method)
            }
            _ => None,
        });
        let Some(method) = method else {
            continue;
        };
        let name = &method.sig.ident;
        let hook_ident = Ident::new(hook, name.span());
        let (extra_param, extra_arg) = match hook {
            "cog_after_invoke" => (
                quote!(, result: ::discord::error::Result<()>),
                quote!(, result),
            ),
            "cog_error" => (quote!(, err: ::discord::error::Error), quote!(, err)),
            _ => (quote!(), quote!()),
        };
        let method_extra = match hook {
            "cog_after_invoke" => {
                let arg = adapt_method_arg(method, 2, quote!(result), false);
                quote!(, #arg)
            }
            "cog_error" => {
                let arg = adapt_method_arg(method, 2, quote!(err), false);
                quote!(, #arg)
            }
            _ => quote!(),
        };
        let ctx = adapt_method_arg(method, 1, quote!(ctx), true);
        let call = callback_result(
            quote!(<#self_ty>::#name(self, #ctx #method_extra).await),
            &method.sig.output,
        );
        trait_hooks.push(quote! {
            async fn #hook_ident(&self, ctx: &::discord::prelude::Context #extra_param) -> ::discord::error::Result<()> { #call }
        });
        let closure_args = match hook {
            "cog_after_invoke" => quote!(ctx, result),
            "cog_error" => quote!(ctx, err),
            _ => quote!(ctx),
        };
        builder_hooks.extend(quote! {
            .#hook_ident({
                let __cog = __self_arc.clone();
                ::std::sync::Arc::new(move |#closure_args| {
                    let __cog = __cog.clone();
                    Box::pin(async move {
                        ::discord::ext::commands::Cog::#hook_ident(__cog.as_ref(), &ctx #extra_arg).await
                    })
                })
            })
        });
    }

    for item in &mut clean_impl.items {
        let ImplItem::Fn(method) = item else {
            continue;
        };
        let name = &method.sig.ident;
        let command = method.attrs.iter().find(|a| a.path().is_ident("command"));
        let slash = method.attrs.iter().find(|a| a.path().is_ident("slash"));
        let hybrid = method.attrs.iter().find(|a| a.path().is_ident("hybrid"));
        let event = method
            .attrs
            .iter()
            .find(|a| a.path().is_ident("event") || a.path().is_ident("listener"));
        if let Some(attr) = command.or(slash).or(hybrid) {
            let attrs = parse_cmd_attrs(
                &attr
                    .meta
                    .require_list()
                    .map(|a| a.tokens.clone())
                    .unwrap_or_default(),
            );
            if let Some(message) = &attrs.localization_error {
                return quote!(compile_error!(#message););
            }
            let max_concurrency_call = {
                let hybrid_key = hybrid.map(|_| {
                    quote!(concat!(
                        module_path!(),
                        "::",
                        stringify!(#self_ty),
                        "::",
                        stringify!(#name)
                    ))
                });
                max_concurrency_call(
                    attrs.max_concurrency,
                    attrs.concurrency_per.as_deref(),
                    attrs.concurrency_wait,
                    hybrid_key.as_ref(),
                )
            };
            let cmd_name = attrs
                .name
                .clone()
                .unwrap_or_else(|| name.to_string().replace('_', "-"));
            let description = attrs
                .description
                .clone()
                .or_else(|| doc_description(&method.attrs))
                .unwrap_or_else(|| format!("The {cmd_name} command"));
            let error_handler = cog_error_handler(&attrs, &input);
            let extra: Vec<_> = method
                .sig
                .inputs
                .iter()
                .skip(2)
                .filter_map(|arg| match arg {
                    FnArg::Typed(arg) => Some(arg),
                    _ => None,
                })
                .collect();
            let extra_names: Vec<_> = extra
                .iter()
                .filter_map(|arg| match arg.pat.as_ref() {
                    Pat::Ident(pat) => Some(&pat.ident),
                    _ => None,
                })
                .collect();
            if command.is_some() || hybrid.is_some() {
                let cog = Ident::new("__prepared_cog", Span::mixed_site());
                let prepare = match prefix_prepare(
                    &extra,
                    quote!(#cog.#name),
                    quote!(let #cog = __cog.clone();),
                ) {
                    Ok(prepare) => prepare,
                    Err(err) => return err.into_compile_error(),
                };
                let aliases: Vec<_> = attrs
                    .aliases
                    .iter()
                    .map(|alias| quote!(.alias(#alias)))
                    .collect();
                let hidden = attrs.hidden;
                let hybrid_key = hybrid.map(|_| {
                    quote!(concat!(
                        module_path!(),
                        "::",
                        stringify!(#self_ty),
                        "::",
                        stringify!(#name)
                    ))
                });
                let checks = build_check_cooldown_with_key(
                    &attrs.check,
                    &attrs.cooldown,
                    hybrid_key.as_ref(),
                );
                registrations.push(quote! {
                    {
                        let __cog = __self_arc.clone();
                        #add_prefix(::discord::ext::commands::Command::prepared_builder(
                            #cmd_name, #prepare,
                        ).description(#description) #(#aliases)* .hidden(#hidden) #checks #error_handler #builder_hooks #max_concurrency_call .build()) #prefix_await;
                    }
                });
            }
            if slash.is_some() || hybrid.is_some() {
                let (options, extracts) = match slash_params(&extra) {
                    Ok(params) => params,
                    Err(err) => return err.into_compile_error(),
                };
                let guild_only = attrs.guild_only.then(
                    || quote!(.check(::discord::app_commands::checks::prelude::guild_only())),
                );
                let app_checks = build_app_checks(&attrs.check, &attrs.app_check);
                let hybrid_key = hybrid.map(|_| {
                    quote!(concat!(
                        module_path!(),
                        "::",
                        stringify!(#self_ty),
                        "::",
                        stringify!(#name)
                    ))
                });
                let cooldown =
                    build_check_cooldown_with_key(&None, &attrs.cooldown, hybrid_key.as_ref());
                let availability_call =
                    availability_call(&attrs.contexts, &attrs.installation_types);
                let default_member_permissions_call =
                    default_member_permissions_call(&attrs.default_member_permissions);
                let localizations_call = {
                    let name_pairs = attrs
                        .name_localizations
                        .iter()
                        .map(|(locale, text)| quote!((#locale.to_string(), #text.to_string())));
                    let description_pairs = attrs
                        .description_localizations
                        .iter()
                        .map(|(locale, text)| quote!((#locale.to_string(), #text.to_string())));
                    quote!(.localizations(::std::vec![#(#name_pairs),*], ::std::vec![#(#description_pairs),*]))
                };
                registrations.push(quote! {
                    {
                        let __cog = __self_arc.clone();
                        #add_slash(::discord::app_commands::SlashCommand::builder(
                            #cmd_name, #description,
                            ::std::sync::Arc::new(move |ctx: ::discord::prelude::Context| {
                                let __cog = __cog.clone();
                                Box::pin(async move {
                                    #(#extracts)*
                                    __cog.#name(ctx, #(#extra_names),*).await
                                })
                            }),
                        ) #(#options)* #guild_only #app_checks #cooldown #error_handler #builder_hooks #localizations_call #availability_call #default_member_permissions_call #max_concurrency_call .build())?;
                    }
                });
            }
            method.attrs.retain(|a| {
                !a.path().is_ident("command")
                    && !a.path().is_ident("slash")
                    && !a.path().is_ident("hybrid")
            });
            for arg in &mut method.sig.inputs {
                if let FnArg::Typed(arg) = arg {
                    arg.attrs.retain(|a| {
                        !a.path().is_ident("rest")
                            && !a.path().is_ident("flags")
                            && !a.path().is_ident("param")
                            && !a.path().is_ident("autocomplete")
                    });
                }
            }
            auto_wrap_block(&mut method.block);
        } else if let Some(attr) = event {
            let tokens = attr
                .meta
                .require_list()
                .map(|a| a.tokens.clone())
                .unwrap_or_default();
            let event = match event_name(tokens, name) {
                Ok(event) => event,
                Err(err) => return err.into_compile_error(),
            };
            let spec = match event_spec(
                &event,
                method.sig.inputs.len().saturating_sub(1),
                name.span(),
            ) {
                Ok(spec) => spec,
                Err(err) => return err.into_compile_error(),
            };
            let args = &spec.args;
            let dispatch = event_dispatch(
                spec.clone(),
                quote!(self.0.#name(#(#args),*).await),
                &method.sig.output,
                &event,
            );
            registrations.push(quote! {
                {
                    struct __Listener<T>(::std::sync::Arc<T>);
                    #[::discord::prelude::async_trait]
                    impl #impl_generics ::discord::gateway::EventHandler for __Listener<#self_ty> #where_clause { #dispatch }
                    bot.add_listener(__Listener(__self_arc.clone()));
                }
            });
            method
                .attrs
                .retain(|a| !a.path().is_ident("event") && !a.path().is_ident("listener"));
        }
        method.attrs.retain(|a| !a.path().is_ident("on_error"));
    }
    quote! {
        #clean_impl
        #[::discord::prelude::async_trait]
        impl #impl_generics ::discord::ext::commands::Cog for #self_ty #where_clause {
            fn name(&self) -> &str {
                ::std::any::type_name::<Self>().rsplit("::").next().unwrap_or(stringify!(#self_ty))
            }
            fn register<'__a>(self: ::std::sync::Arc<Self>, bot: &'__a mut ::discord::ext::commands::Bot) -> ::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::discord::error::Result<()>> + Send + '__a>> {
                let __self_arc = self;
                Box::pin(async move { #create_group #create_prefix_group #(#registrations)* #finish_group #finish_prefix_group Ok(()) })
            }
            #(#trait_hooks)*
        }
    }
}

fn attr_metas(attr: proc_macro2::TokenStream) -> syn::Result<Punctuated<syn::Meta, Comma>> {
    Punctuated::<syn::Meta, Comma>::parse_terminated.parse2(attr)
}

fn meta_string(meta: &syn::Meta) -> Option<String> {
    let syn::Meta::NameValue(value) = meta else {
        return None;
    };
    let Expr::Lit(ExprLit {
        lit: Lit::Str(value),
        ..
    }) = &value.value
    else {
        return None;
    };
    Some(value.value())
}

fn meta_string_named(meta: &syn::Meta, name: &str) -> Option<String> {
    (meta.path().is_ident(name))
        .then(|| meta_string(meta))
        .flatten()
}

fn meta_ident(meta: &syn::Meta) -> Option<String> {
    let syn::Meta::NameValue(value) = meta else {
        return None;
    };
    match &value.value {
        Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
        Expr::Lit(ExprLit {
            lit: Lit::Str(value),
            ..
        }) => Some(value.value()),
        _ => None,
    }
}

fn view_impl(
    attr: proc_macro2::TokenStream,
    mut input: ItemImpl,
) -> syn::Result<proc_macro2::TokenStream> {
    let attrs = attr_metas(attr)?;
    let mut timeout = None;
    let mut persistent = false;
    for meta in attrs {
        if meta.path().is_ident("timeout") {
            if let syn::Meta::NameValue(value) = meta {
                if let Expr::Lit(ExprLit {
                    lit: Lit::Int(seconds),
                    ..
                }) = value.value
                {
                    timeout = Some(seconds.base10_parse::<u64>()?);
                }
            }
        } else if meta.path().is_ident("persistent") {
            persistent = match &meta {
                syn::Meta::Path(_) => true,
                syn::Meta::NameValue(value) => {
                    matches!(value.value, Expr::Lit(ExprLit { lit: Lit::Bool(ref value), .. }) if value.value)
                }
                _ => false,
            };
        }
    }
    let self_ty = &input.self_ty;
    let (impl_generics, _, where_clause) = input.generics.split_for_impl();
    let mut component_builders = Vec::new();
    let mut dispatch_arms = Vec::new();
    for item in &mut input.items {
        let ImplItem::Fn(method) = item else {
            continue;
        };
        let component_attr = method
            .attrs
            .iter()
            .find(|attr| attr.path().is_ident("button") || attr.path().is_ident("select"));
        let Some(component_attr) = component_attr else {
            continue;
        };
        let is_button = component_attr.path().is_ident("button");
        let method_name = &method.sig.ident;
        let handler_id = method_name.to_string();
        let component_id = if persistent {
            quote!(format!("persist:{}:{}", stringify!(#self_ty), #handler_id))
        } else {
            quote!(#handler_id)
        };
        let id = handler_id;
        let args: Vec<_> = method.sig.inputs.iter().skip(1).collect();
        let call = match (is_button, args.len()) {
            (true, 1) => quote!(self.#method_name(ctx).await),
            (false, 2) => quote!(self.#method_name(ctx, values).await),
            (_, 1) if !is_button => quote!(self.#method_name(ctx).await),
            _ => return Err(syn::Error::new_spanned(&method.sig, "view handlers must take (&mut self, Context) or (&mut self, Context, values) for select menus")),
        };
        let callback = callback_result(call, &method.sig.output);
        dispatch_arms.push(quote!(#id => #callback,));
        let options = match &component_attr.meta {
            syn::Meta::List(list) => attr_metas(list.tokens.clone())?,
            _ => Punctuated::new(),
        };
        if is_button {
            let label = options
                .iter()
                .find_map(|meta| meta_string_named(meta, "label"))
                .unwrap_or_else(|| id.clone());
            let style = options
                .iter()
                .find(|meta| meta.path().is_ident("style"))
                .and_then(meta_ident)
                .unwrap_or_else(|| "primary".into());
            let style = match style.as_str() {
                "primary" | "blurple" => {
                    quote!(::discord::serenity::model::application::ButtonStyle::Primary)
                }
                "secondary" | "gray" | "grey" => {
                    quote!(::discord::serenity::model::application::ButtonStyle::Secondary)
                }
                "success" | "green" => {
                    quote!(::discord::serenity::model::application::ButtonStyle::Success)
                }
                "danger" | "red" => {
                    quote!(::discord::serenity::model::application::ButtonStyle::Danger)
                }
                _ => {
                    return Err(syn::Error::new_spanned(
                        component_attr,
                        "unsupported button style",
                    ))
                }
            };
            let disabled = options.iter().any(|meta| meta.path().is_ident("disabled"));
            component_builders.push(quote! {
                ::discord::serenity::builder::CreateActionRow::Buttons(vec![
                    ::discord::serenity::builder::CreateButton::new(#component_id).label(#label).style(#style).disabled(#disabled)
                ])
            });
        } else {
            let placeholder = options
                .iter()
                .find_map(|meta| meta_string_named(meta, "placeholder"))
                .unwrap_or_default();
            let options_expr = options
                .iter()
                .find(|meta| meta.path().is_ident("options"))
                .and_then(|meta| match meta {
                    syn::Meta::NameValue(value) => match &value.value {
                        Expr::Array(array) => Some(array),
                        _ => None,
                    },
                    _ => None,
                });
            let Some(options_expr) = options_expr else {
                return Err(syn::Error::new_spanned(
                    component_attr,
                    "select menus require options = [(label, value), ...]",
                ));
            };
            let mut select_options = Vec::new();
            for option in &options_expr.elems {
                let Expr::Tuple(tuple) = option else {
                    return Err(syn::Error::new_spanned(
                        option,
                        "select options must be (label, value) pairs",
                    ));
                };
                if tuple.elems.len() != 2 {
                    return Err(syn::Error::new_spanned(
                        option,
                        "select options must be (label, value) pairs",
                    ));
                }
                let label = &tuple.elems[0];
                let value = &tuple.elems[1];
                select_options.push(quote!(::discord::serenity::builder::CreateSelectMenuOption::new(#label, #value)));
            }
            component_builders.push(quote! {
                ::discord::serenity::builder::CreateActionRow::SelectMenu(
                    ::discord::serenity::builder::CreateSelectMenu::new(
                        #component_id,
                        ::discord::serenity::builder::CreateSelectMenuKind::String { options: vec![#(#select_options),*] },
                    ).placeholder(#placeholder)
                )
            });
        }
        method
            .attrs
            .retain(|attr| !attr.path().is_ident("button") && !attr.path().is_ident("select"));
    }
    let timeout = timeout
        .map(|seconds| quote!(Some(::std::time::Duration::from_secs(#seconds))))
        .unwrap_or_else(|| quote!(None));
    let persistent = persistent;
    Ok(quote! {
        #input
        #[::discord::prelude::async_trait]
        impl #impl_generics ::discord::ui::InteractiveView for #self_ty #where_clause {
            fn name(&self) -> &'static str { stringify!(#self_ty) }
            fn timeout(&self) -> Option<::std::time::Duration> { #timeout }
            fn components(&self) -> Vec<::discord::serenity::builder::CreateActionRow> {
                vec![#(#component_builders),*]
            }
            async fn on_component(
                &mut self,
                ctx: ::discord::ext::commands::Context,
                custom_id: &str,
                values: Vec<String>,
            ) -> ::discord::error::Result<()> {
                match custom_id {
                    #(#dispatch_arms)*
                    _ => Err(::discord::error::Error::other(format!("unknown view component: {custom_id}"))),
                }
            }
            fn persistent(&self) -> bool { #persistent }
        }
    })
}

// ── #[view] ───────────────────────────────────────────────────────────────────

/// Implement an interactive view from methods marked `#[button]` and `#[select]`.
/// Supports a timeout in seconds or `persistent` views reconstructed from `Default`.
#[proc_macro_attribute]
pub fn view(attr: TokenStream, item: TokenStream) -> TokenStream {
    if let Ok(input) = syn::parse::<ItemImpl>(item.clone()) {
        return view_impl(attr.into(), input)
            .unwrap_or_else(|err| err.into_compile_error())
            .into();
    }
    item
}

fn modal_struct(
    attr: proc_macro2::TokenStream,
    mut input: ItemStruct,
) -> syn::Result<proc_macro2::TokenStream> {
    let attrs = attr_metas(attr)?;
    let title = attrs
        .iter()
        .find_map(|meta| meta_string_named(meta, "title"))
        .unwrap_or_else(|| input.ident.to_string());
    let custom_id = attrs
        .iter()
        .find(|meta| meta.path().is_ident("custom_id"))
        .and_then(meta_string)
        .unwrap_or_else(|| input.ident.to_string());
    let name = &input.ident;
    let syn::Fields::Named(fields) = &mut input.fields else {
        return Err(syn::Error::new_spanned(
            &input,
            "modal forms require named fields",
        ));
    };
    let mut builders = Vec::new();
    let mut initializers = Vec::new();
    for field in &mut fields.named {
        let field_name = field.ident.as_ref().expect("named field");
        let id = field_name.to_string();
        let ty = &field.ty;
        let options = field
            .attrs
            .iter()
            .find(|attr| attr.path().is_ident("input"))
            .and_then(|attr| match &attr.meta {
                syn::Meta::List(list) => attr_metas(list.tokens.clone()).ok(),
                _ => None,
            })
            .unwrap_or_default();
        let label = options
            .iter()
            .find_map(|meta| meta_string_named(meta, "label"))
            .unwrap_or_else(|| id.clone());
        let style = options
            .iter()
            .find(|meta| meta.path().is_ident("style"))
            .and_then(meta_ident)
            .unwrap_or_else(|| "short".into());
        let style = match style.as_str() {
            "short" => quote!(::discord::serenity::model::application::InputTextStyle::Short),
            "paragraph" => {
                quote!(::discord::serenity::model::application::InputTextStyle::Paragraph)
            }
            _ => {
                return Err(syn::Error::new_spanned(
                    field,
                    "input style must be short or paragraph",
                ))
            }
        };
        let mut setters = Vec::new();
        for option in &options {
            if let Some(value) = meta_string(option) {
                if option.path().is_ident("placeholder") {
                    setters.push(quote!(.placeholder(#value)));
                }
            } else if let syn::Meta::NameValue(value) = option {
                if value.path.is_ident("max") || value.path.is_ident("max_length") {
                    if let Expr::Lit(ExprLit {
                        lit: Lit::Int(max), ..
                    }) = &value.value
                    {
                        let max = max.base10_parse::<u16>()?;
                        setters.push(quote!(.max_length(#max)));
                    }
                }
            }
        }
        let required = options.iter().any(|meta| meta.path().is_ident("required"));
        setters.push(quote!(.required(#required)));
        builders.push(quote! {
            ::discord::serenity::builder::CreateActionRow::InputText(
                ::discord::serenity::builder::CreateInputText::new(#style, #label, #id) #(#setters)*
            )
        });
        let is_string = matches!(ty, Type::Path(path) if path.path.is_ident("String"));
        let parse = if is_string {
            quote!(value.clone())
        } else {
            quote!(value.parse::<#ty>().map_err(|error| ::discord::error::Error::other(format!("invalid input `{}`: {}", #id, error)))?)
        };
        initializers.push(quote! {
            #field_name: {
                let value = inputs.get(#id).ok_or_else(|| ::discord::error::Error::other(format!("missing modal input `{}`", #id)))?;
                #parse
            }
        });
        field.attrs.retain(|attr| !attr.path().is_ident("input"));
    }
    Ok(quote! {
        #input
        impl ::discord::ui::ModalForm for #name {
            fn title() -> &'static str { #title }
            fn base_name() -> &'static str { #custom_id }
            fn build(custom_id: &str) -> ::discord::serenity::builder::CreateModal {
                ::discord::serenity::builder::CreateModal::new(custom_id, Self::title())
                    .components(vec![#(#builders),*])
            }
            fn from_inputs(inputs: &::std::collections::HashMap<String, String>) -> ::discord::error::Result<Self> {
                Ok(Self { #(#initializers),* })
            }
        }
    })
}

fn modal_impl(mut input: ItemImpl) -> syn::Result<proc_macro2::TokenStream> {
    let self_ty = &input.self_ty;
    let (impl_generics, _, where_clause) = input.generics.split_for_impl();
    let Some(method) = input.items.iter_mut().find_map(|item| match item {
        ImplItem::Fn(method) if method.sig.ident == "on_submit" => Some(method),
        _ => None,
    }) else {
        return Err(syn::Error::new_spanned(
            &input,
            "modal impl requires an async on_submit method",
        ));
    };
    if method.sig.asyncness.is_none() || method.sig.receiver().is_none() {
        return Err(syn::Error::new_spanned(
            &method.sig,
            "on_submit must be an async method taking self",
        ));
    }
    let method_name = &method.sig.ident;
    let ctx = adapt_method_arg(method, 1, quote!(ctx), false);
    let call = callback_result(
        quote!(<#self_ty>::#method_name(self, #ctx).await),
        &method.sig.output,
    );
    method.attrs.retain(|attr| !attr.path().is_ident("modal"));
    Ok(quote! {
        #input
        impl #impl_generics ::discord::ui::ModalHandler for #self_ty #where_clause {
            fn on_submit(
                self,
                ctx: ::discord::ext::commands::Context,
            ) -> ::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::discord::error::Result<()>> + Send>> {
                Box::pin(async move { #call })
            }
        }
    })
}

// ── #[modal] ──────────────────────────────────────────────────────────────────

/// Define a modal form on a struct, or its submit handler on an impl block.
/// Struct fields use `#[input]`; open the completed form with `Context::open_modal`.
#[proc_macro_attribute]
pub fn modal(attr: TokenStream, item: TokenStream) -> TokenStream {
    if let Ok(input) = syn::parse::<ItemStruct>(item.clone()) {
        return modal_struct(attr.into(), input)
            .unwrap_or_else(|err| err.into_compile_error())
            .into();
    }
    if let Ok(input) = syn::parse::<ItemImpl>(item.clone()) {
        return modal_impl(input)
            .unwrap_or_else(|err| err.into_compile_error())
            .into();
    }
    item
}

// ── Marker attributes ────────────────────────────────────────────────────────

/// Adapt a named gateway-event function into a handler constructor.
/// Register it with `Bot::event_handler` or `Bot::add_listener`.
#[proc_macro_attribute]
pub fn event(attr: TokenStream, item: TokenStream) -> TokenStream {
    standalone_event(attr, item)
        .unwrap_or_else(|err| err.into_compile_error())
        .into()
}

/// Preserve a check function as a marker; configure the check explicitly on a command or bot.
#[proc_macro_attribute]
pub fn check(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Preserve the annotated item as a marker without installing a rate limit.
/// Configure limits with `cooldown = "1/5, per = user"` on a command attribute instead.
#[proc_macro_attribute]
pub fn cooldown(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Preserve an error-handler function; install it with `Bot::on_error` or `error = handler`.
#[proc_macro_attribute]
pub fn on_error(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Preserve a setup function; call it explicitly before running the bot.
#[proc_macro_attribute]
pub fn setup(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Adapt a standalone gateway listener, or mark a listener method inside `#[cog]`.
/// Standalone constructors must be registered with the bot explicitly.
#[proc_macro_attribute]
pub fn listener(attr: TokenStream, item: TokenStream) -> TokenStream {
    standalone_event(attr, item)
        .unwrap_or_else(|err| err.into_compile_error())
        .into()
}

/// Preserve the annotated item as a marker without creating a command group.
/// Build groups explicitly with `CommandGroup` or `SlashCommandGroup`.
#[proc_macro_attribute]
pub fn group(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Mark a button callback inside `#[view]`, which consumes its label, style, and row options.
/// Outside a view this marker preserves the item unchanged.
#[proc_macro_attribute]
pub fn button(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Mark a select callback inside `#[view]`, which consumes its menu metadata and options.
/// Outside a view this marker preserves the item unchanged.
#[proc_macro_attribute]
pub fn select(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Mark a modal field with label, style, and validation metadata for `#[modal]`.
/// The modal macro consumes this field attribute; this standalone macro preserves its input.
#[proc_macro_attribute]
pub fn input(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Generate a prefix converter for a unit enum. Use `#[choice(rename = "...")]`
/// to override the exact spelling of a variant.
#[proc_macro_derive(Choices, attributes(choice))]
pub fn choices_derive(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as syn::DeriveInput);
    choices_logic(input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn choices_logic(input: syn::DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = input.ident;
    let syn::Data::Enum(data) = input.data else {
        return Err(syn::Error::new_spanned(
            name,
            "Choices requires a unit enum",
        ));
    };
    let mut labels = Vec::new();
    let mut variants = Vec::new();
    for variant in data.variants {
        if !matches!(variant.fields, syn::Fields::Unit) {
            return Err(syn::Error::new_spanned(
                variant,
                "Choices variants must be unit variants",
            ));
        }
        let mut rename = None;
        for attr in variant
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("choice"))
        {
            attr.parse_nested_meta(|meta| {
                if !meta.path.is_ident("rename") || rename.is_some() {
                    return Err(meta.error("expected a single `rename = \"...\"`"));
                }
                rename = Some(meta.value()?.parse::<syn::LitStr>()?.value());
                Ok(())
            })?;
        }
        let ident = variant.ident;
        let raw = ident.to_string();
        let label = rename.unwrap_or_else(|| raw.strip_prefix("r#").unwrap_or(&raw).to_owned());
        if label.is_empty() || labels.contains(&label) {
            return Err(syn::Error::new_spanned(
                ident,
                "choice names must be nonempty and unique",
            ));
        }
        labels.push(label);
        variants.push(ident);
    }
    if labels.is_empty() {
        return Err(syn::Error::new_spanned(
            name,
            "Choices requires at least one variant",
        ));
    }
    let expected = format!("expected one of: {}", labels.join(", "));
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics ::discord::ext::commands::Converter for #name #ty_generics #where_clause {
            fn convert(_: &::discord::prelude::Context, input: &str)
                -> ::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::discord::error::Result<Self>> + Send>>
            {
                let result = match input {
                    #(#labels => Ok(Self::#variants),)*
                    _ => Err(::discord::error::ConversionError::ParseFailed {
                        input: input.to_owned(), target_type: stringify!(#name), reason: #expected.into(),
                    }.into()),
                };
                Box::pin(async move { result })
            }
        }
    })
}

/// Generate named flag parsing for a prefix-command struct parameter.
#[proc_macro_derive(Flags)]
pub fn flags_derive(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as syn::DeriveInput);
    flags_logic(input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn flags_logic(input: syn::DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = input.ident;
    let syn::Data::Struct(syn::DataStruct {
        fields: syn::Fields::Named(fields),
        ..
    }) = input.data
    else {
        return Err(syn::Error::new_spanned(
            name,
            "Flags requires a struct with named fields",
        ));
    };
    let mut specs = Vec::new();
    let mut initializers = Vec::new();
    for field in fields.named {
        let ident = field.ident.expect("named flag field");
        let ty = field.ty;
        let raw = ident.to_string();
        let flag = raw.strip_prefix("r#").unwrap_or(&raw).replace('_', "-");
        let switch = type_is(&ty, "bool");
        specs.push(quote!((#flag, #switch)));
        let conversion =
            quote!(<_ as ::discord::ext::commands::Converter>::convert(ctx, value).await?);
        let initializer = if type_is(&ty, "Option") {
            quote!(match values.get(#flag) { Some(value) => Some(#conversion), None => None })
        } else if switch {
            quote!(match values.get(#flag) { Some(value) => #conversion, None => false })
        } else {
            let missing = format!("--{flag}");
            quote!({
                let value = values.get(#flag).ok_or(::discord::error::ConversionError::MissingArgument { target_type: #missing })?;
                #conversion
            })
        };
        initializers.push(quote!(#ident: #initializer));
    }
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics ::discord::ext::commands::FlagArguments for #name #ty_generics #where_clause {
            fn parse_flags(ctx: &::discord::prelude::Context, input: &str)
                -> ::std::pin::Pin<Box<dyn ::std::future::Future<Output = ::discord::error::Result<Self>> + Send>>
            {
                let values = ::discord::ext::commands::parse_flag_values(input, &[#(#specs),*]);
                let ctx = ctx.clone();
                Box::pin(async move {
                    let values = values?;
                    let ctx = &ctx;
                    let _ = (&values, ctx);
                    Ok(Self { #(#initializers),* })
                })
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_task(attr: proc_macro2::TokenStream) -> syn::Result<proc_macro2::TokenStream> {
        task_loop_logic(
            attr,
            syn::parse_quote! {
                async fn scheduled(_state: Arc<BotState>) -> Result<()> { Ok(()) }
            },
        )
    }

    #[test]
    fn context_attributes_validate_and_generate_typed_builder_calls() {
        let attrs = parse_cmd_attrs(&quote!(
            contexts = ["guild", "bot_dm", "private_channel"],
            installation_types = ["guild", "user"]
        ));
        assert!(attrs.localization_error.is_none());
        let calls = availability_call(&attrs.contexts, &attrs.installation_types).to_string();
        for variant in ["Guild", "BotDm", "PrivateChannel", "User"] {
            assert!(calls.contains(variant));
        }
        for input in [
            quote!(contexts = []),
            quote!(contexts = ["invalid"]),
            quote!(installation_types = ["bot_dm"]),
            quote!(contexts = "guild"),
        ] {
            assert!(parse_cmd_attrs(&input).localization_error.is_some());
        }
    }

    #[test]
    fn task_time_lists_use_the_selected_timezone_and_keep_hooks() {
        let expanded = expand_task(quote!(
            times = ["18:30", "07:00", "07:00"],
            timezone = "Europe/Berlin",
            before_loop = before,
            after_loop = after,
            error = on_error
        ))
        .unwrap();
        let text = expanded.to_string();
        assert!(text.contains("TaskLoop :: at_times"));
        assert!(text.contains("& [\"18:30\" , \"07:00\" , \"07:00\"]"));
        assert!(text.contains("\"Europe/Berlin\""));
        assert!(text.contains("configure_hooks"));
        for hook in ["before", "after", "on_error"] {
            assert!(text.contains(hook));
        }
        // Parsing the output proves the expansion remains a valid Rust item.
        syn::parse2::<ItemFn>(expanded).unwrap();
    }

    #[test]
    fn task_fixed_times_default_to_utc_and_single_time_stays_compatible() {
        let list = expand_task(quote!(times = ["00:00", "23:59"]))
            .unwrap()
            .to_string();
        assert!(list.contains("TaskLoop :: at_times"));
        assert!(list.contains("\"UTC\""));
        let single = expand_task(quote!(time = "07:00")).unwrap().to_string();
        assert!(single.contains("TaskLoop :: daily_utc"));
        assert!(!single.contains("at_times"));
        let zoned = expand_task(quote!(time = "07:00", timezone = "America/New_York"))
            .unwrap()
            .to_string();
        assert!(zoned.contains("TaskLoop :: at_times"));
        assert!(zoned.contains("& [\"07:00\"]"));
        assert!(zoned.contains("\"America/New_York\""));
    }

    #[test]
    fn task_time_lists_reject_invalid_schedules_and_timezone_options() {
        for attr in [
            quote!(times = []),
            quote!(times = "07:00"),
            quote!(times = [700]),
            quote!(times = ["24:00"]),
            quote!(times = ["07:60"]),
            quote!(times = ["7:00"]),
            quote!(times = ["07:00:00"]),
            quote!(times = ["０７:00"]),
            quote!(times = ["07:00"], time = "08:00"),
            quote!(times = ["07:00"], seconds = 30),
            quote!(times = ["07:00"], timezone = "UTC", timezone = "UTC"),
            quote!(times = ["07:00"], timezone = 0),
            quote!(times = ["07:00"], timezone = ""),
            quote!(seconds = 30, timezone = "UTC"),
            quote!(timezone = "UTC"),
            quote!(times = ["07:00"], unknown = "value"),
        ] {
            assert!(expand_task(attr.clone()).is_err(), "accepted {attr}");
        }
    }

    #[test]
    fn prefix_layout_rejects_unreachable_parameters() {
        let prepare = |func: ItemFn| {
            let params: Vec<_> = func
                .sig
                .inputs
                .iter()
                .skip(1)
                .filter_map(|arg| match arg {
                    FnArg::Typed(arg) => Some(arg),
                    _ => None,
                })
                .collect();
            prefix_prepare(&params, quote!(handler), quote!())
        };
        for (func, expected) in [
            (
                syn::parse_quote!(
                    fn bad(ctx: Context, #[flags] flags: Flags, n: i64) {}
                ),
                "final prefix parameter",
            ),
            (
                syn::parse_quote!(
                    fn bad(ctx: Context, #[rest] tail: String, n: i64) {}
                ),
                "final prefix parameter",
            ),
            (
                syn::parse_quote!(
                    fn bad(ctx: Context, nums: Vec<i64>, n: i64) {}
                ),
                "immediately before",
            ),
            (
                syn::parse_quote!(
                    fn bad(
                        ctx: Context,
                        #[rest]
                        #[flags]
                        x: Flags,
                    ) {
                    }
                ),
                "cannot be combined",
            ),
        ] {
            assert!(prepare(func).unwrap_err().to_string().contains(expected));
        }
        assert!(prepare(syn::parse_quote!(
            fn ok(ctx: Context, nums: Vec<i64>, #[rest] tail: String) {}
        ))
        .is_ok());
    }

    #[test]
    fn autocomplete_metadata_supports_string_integer_number_and_strips_helpers() {
        let mut func: ItemFn = syn::parse_quote! {
            async fn pick(ctx: Context,
                #[param(rename = "fruit")] #[autocomplete = providers::fruit] text: String,
                #[autocomplete = providers::count] count: Option<i64>,
                #[autocomplete = providers::ratio] ratio: Option<f64>) {}
        };
        let params: Vec<_> = func
            .sig
            .inputs
            .iter()
            .skip(1)
            .map(|arg| match arg {
                FnArg::Typed(arg) => arg,
                _ => unreachable!(),
            })
            .collect();
        let (options, _) = slash_params(&params).unwrap();
        assert!(options[0].to_string().contains("providers :: fruit"));
        assert!(options[0].to_string().contains("IntoAutocompleteChoices"));
        assert!(options[1].to_string().contains("providers :: count"));
        assert!(options[2].to_string().contains("providers :: ratio"));
        strip_param_attrs(&mut func);
        assert!(!quote!(#func).to_string().contains("autocomplete"));
        for arg in [
            quote!(#[autocomplete = suggest] value: bool),
            quote!(#[autocomplete = suggest] value: Attachment),
            quote!(#[autocomplete(suggest)] value: String),
            quote!(#[autocomplete = "suggest"] value: String),
            quote!(#[autocomplete = a] #[autocomplete = b] value: String),
        ] {
            let FnArg::Typed(param) = syn::parse2::<FnArg>(arg).unwrap() else {
                unreachable!()
            };
            assert!(slash_params(&[&param]).is_err());
        }
    }

    #[test]
    fn static_choices_are_typed_and_attachment_extracts_in_optional_signatures() {
        let valid: ItemFn = syn::parse_quote! {
            async fn upload(ctx: Context,
                #[param(choices = ["a", ("Nhãn", "b")])] text: String,
                #[param(choices = [("Min", -2147483648i64), ("Max", 2147483647)])] count: Option<i64>,
                #[param(choices = [("Quarter", -1.25f64), ("Half", 0.5)])] ratio: f64,
                file: Option<Attachment>) {}
        };
        let params: Vec<_> = valid
            .sig
            .inputs
            .iter()
            .skip(1)
            .map(|arg| match arg {
                FnArg::Typed(arg) => arg,
                _ => unreachable!(),
            })
            .collect();
        let (options, extracts) = slash_params(&params).unwrap();
        assert!(options[0].to_string().contains("string_choice"));
        assert!(options[1].to_string().contains("int_choice"));
        assert!(options[2].to_string().contains("number_choice"));
        assert!(extracts[3].to_string().contains("Option < Attachment >"));
        for arg in [
            quote!(#[param(choices = [1])] value: i64),
            quote!(#[param(choices = [("x", 1)])] value: String),
            quote!(#[param(choices = [("x", "1")])] value: i64),
            quote!(#[param(choices = [("x", 1.5)])] value: i64),
            quote!(#[param(choices = [("x", 1)])] value: f64),
            quote!(#[param(choices = [("x", 1.0f32)])] value: f64),
            quote!(#[param(choices = [("x", 1u32)])] value: i64),
            quote!(#[param(choices = [("x", 2147483648)])] value: i64),
            quote!(#[param(choices = [("x", -2147483649)])] value: i64),
            quote!(#[param(choices = [("x", 9007199254740994.0)])] value: f64),
            quote!(#[param(choices = [("x", 1e400)])] value: f64),
            quote!(#[param(choices = [("x", f64::NAN)])] value: f64),
            quote!(#[param(choices = [("x", 1 + 2)])] value: i64),
            quote!(#[param(choices = [(1, "x")])] value: String),
            quote!(#[param(choices = [("", "x")])] value: String),
            quote!(#[param(choices = ["a"])] value: bool),
            quote!(#[param(choices = ["a"])] value: Attachment),
            quote!(#[param(choices = [])] value: String),
            quote!(#[param(choices = VALUES)] value: String),
            quote!(#[param(choices = ["a"], choices = ["b"])] value: String),
            quote!(#[param(choices = ["a"])] #[autocomplete = suggest] value: String),
            quote!(#[autocomplete = suggest] #[param(choices = [("x", 0.5)])] value: Option<f64>),
        ] {
            let FnArg::Typed(param) = syn::parse2::<FnArg>(arg.clone()).unwrap() else {
                unreachable!()
            };
            assert!(
                slash_params(&[&param]).is_err(),
                "accepted invalid parameter: {arg}"
            );
        }
        for expr in [
            syn::parse_quote!(["x"; 26]),
            {
                let values = (0..26).map(|i| format!("v{i}"));
                syn::parse_quote!([#(#values),*])
            },
            {
                let label = "x".repeat(101);
                syn::parse_quote!([(#label, "x")])
            },
            {
                let value = "x".repeat(101);
                syn::parse_quote!([#value])
            },
        ] {
            assert!(slash_choices(&expr, "String").is_err());
        }
    }

    #[test]
    fn slash_parameter_metadata_validates_bounds_and_types() {
        let valid: ItemFn = syn::parse_quote! {
            async fn echo(ctx: Context,
                #[param(rename = "message", describe = "Text", min = 0, max = 6000)] text: String,
                #[param(min = -10, max = 5)] times: Option<i64>,
                #[param(min = -0.5, max = 2.5)] ratio: f64) {}
        };
        let params: Vec<_> = valid
            .sig
            .inputs
            .iter()
            .skip(1)
            .map(|arg| match arg {
                FnArg::Typed(arg) => arg,
                _ => unreachable!(),
            })
            .collect();
        let (options, extracts) = slash_params(&params).unwrap();
        assert_eq!(options.len(), 3);
        assert!(options[0].to_string().contains("\"message\""));
        assert!(extracts[1].to_string().contains("Option < i64 >"));
        let mut stripped = valid;
        strip_param_attrs(&mut stripped);
        assert!(!quote!(#stripped).to_string().contains("param"));
        for param in [
            quote!(#[param(min = 1)] flag: bool),
            quote!(#[param(min = 1.5)] count: i64),
            quote!(#[param(max = 65536)] text: String),
            quote!(#[param(min = -1)] text: String),
            quote!(#[param(max = 0)] text: String),
            quote!(#[param(min = 4, max = 1)] count: i64),
            quote!(#[param(rename = "Bad Name")] text: String),
            quote!(#[param(describe = "")] text: String),
            quote!(#[param(unknown = 1)] text: String),
            quote!(value: Vec<String>),
        ] {
            let arg: FnArg = syn::parse2(param).unwrap();
            let FnArg::Typed(param) = arg else {
                unreachable!()
            };
            assert!(slash_params(&[&param]).is_err());
        }
    }

    #[test]
    fn slash_parameter_renames_must_be_unique() {
        let one: FnArg = syn::parse_quote!(#[param(rename = "same")] first: String);
        let two: FnArg = syn::parse_quote!(#[param(rename = "same")] second: i64);
        let (FnArg::Typed(one), FnArg::Typed(two)) = (one, two) else {
            unreachable!()
        };
        assert!(slash_params(&[&one, &two]).is_err());
    }

    #[test]
    fn hybrid_command_checks_are_adapted_for_slash_commands() {
        let check: Expr = syn::parse_quote!(checks::guild_only());
        let app_check: Expr = syn::parse_quote!(app_checks::guild_only());
        let generated = build_app_checks(&Some(check), &Some(app_check)).to_string();
        assert!(generated
            .contains("impl :: discord :: app_commands :: checks :: AppCheck for __AppCheck"));
        assert!(generated.contains("checks :: guild_only ()"));
        assert!(generated.contains("app_checks :: guild_only ()"));
    }

    #[test]
    fn cog_hook_arguments_adapt_owned_and_borrowed_parameters() {
        let input: ItemImpl = syn::parse_quote! {
            impl ExampleCog {
                async fn cog_error(&self, ctx: &Context, err: &Error) {}
                async fn cog_after_invoke(&self, ctx: Context, result: &Result<()>) {}
            }
        };
        let error = input
            .items
            .iter()
            .find_map(|item| match item {
                ImplItem::Fn(method) if method.sig.ident == "cog_error" => Some(method),
                _ => None,
            })
            .unwrap();
        let after = input
            .items
            .iter()
            .find_map(|item| match item {
                ImplItem::Fn(method) if method.sig.ident == "cog_after_invoke" => Some(method),
                _ => None,
            })
            .unwrap();

        assert_eq!(
            adapt_method_arg(error, 1, quote!(ctx), true).to_string(),
            "ctx"
        );
        assert_eq!(
            adapt_method_arg(error, 2, quote!(err), false).to_string(),
            "& err"
        );
        assert_eq!(
            adapt_method_arg(after, 1, quote!(ctx), true).to_string(),
            "ctx . clone ()"
        );
        assert_eq!(
            adapt_method_arg(after, 2, quote!(result), false).to_string(),
            "& result"
        );
    }

    #[test]
    fn cog_commands_attach_hooks_and_keep_command_error_handlers() {
        let input: ItemImpl = syn::parse_quote! {
            impl ExampleCog {
                #[command(error = custom_error)]
                async fn ping(&self, ctx: Context) -> Result<()> { Ok(()) }
                async fn cog_check(&self, ctx: &Context) -> Result<()> { Ok(()) }
                async fn cog_before_invoke(&self, ctx: &Context) -> Result<()> { Ok(()) }
                async fn cog_after_invoke(&self, ctx: &Context, result: Result<()>) -> Result<()> { Ok(()) }
                async fn cog_error(&self, ctx: &Context, err: &Error) -> Result<()> { Ok(()) }
            }
        };
        let expanded = cog_impl_logic(input, None).to_string();

        for hook in [
            "cog_check",
            "cog_before_invoke",
            "cog_after_invoke",
            "cog_error",
        ] {
            assert!(
                expanded.contains(&format!(". {hook}")),
                "missing builder hook {hook}"
            );
        }
        assert!(expanded.contains(". error_handler"));
        assert!(expanded.contains("custom_error"));
        assert!(expanded.contains("& err"));
    }

    #[test]
    fn view_impl_generates_buttons_and_select_menu_callbacks() {
        let input: ItemImpl = syn::parse_quote! {
            impl ExampleView {
                #[button(label = "Yes", style = success)]
                async fn yes(&mut self, ctx: Context) -> Result<()> { Ok(()) }
                #[select(placeholder = "Pick", options = [("One", "one")])]
                async fn pick(&mut self, ctx: Context, values: Vec<String>) -> Result<()> { Ok(()) }
            }
        };
        let expanded = view_impl(quote!(timeout = 30, persistent), input)
            .unwrap()
            .to_string();

        assert!(expanded.contains("impl :: discord :: ui :: InteractiveView for ExampleView"));
        assert!(expanded.contains("CreateButton :: new"));
        assert!(expanded.contains("persist:{}:{}"));
        assert!(expanded.contains("\"yes\""));
        assert!(expanded.contains("CreateSelectMenuKind :: String"));
        assert!(expanded.contains("Duration :: from_secs (30u64)"));
        assert!(expanded.contains("fn persistent (& self) -> bool { true }"));
        assert!(expanded.contains("self . yes (ctx) . await"));
        assert!(expanded.contains("self . pick (ctx , values) . await"));
    }

    #[test]
    fn modal_macros_generate_form_and_submit_traits() {
        let form: ItemStruct = syn::parse_quote! {
            struct ExampleModal {
                #[input(label = "Message", style = paragraph, max = 500, required)]
                body: String,
            }
        };
        let form = modal_struct(quote!(title = "Feedback", custom_id = "feedback"), form)
            .unwrap()
            .to_string();
        assert!(form.contains("impl :: discord :: ui :: ModalForm for ExampleModal"));
        assert!(form.contains("CreateInputText :: new"));
        assert!(form.contains("max_length (500u16)"));
        assert!(form.contains("value . clone ()"));

        let handler: ItemImpl = syn::parse_quote! {
            impl ExampleModal {
                async fn on_submit(self, ctx: Context) -> Result<()> { Ok(()) }
            }
        };
        let handler = modal_impl(handler).unwrap().to_string();
        assert!(handler.contains("impl :: discord :: ui :: ModalHandler for ExampleModal"));
        assert!(handler.contains("on_submit (self , ctx) . await"));
        assert!(handler.contains("Box :: pin (async move"));
    }

    #[test]
    fn cog_listeners_generate_gateway_dispatch_and_registration() {
        let input: ItemImpl = syn::parse_quote! {
            impl ExampleCog {
                #[listener]
                async fn on_thread_create(
                    &self,
                    ctx: ::discord::gateway::EventContext,
                    thread: ::discord::model::GuildChannel,
                ) {}
            }
        };
        let expanded = cog_impl_logic(input, None).to_string();

        assert!(expanded.contains("bot . add_listener"));
        assert!(expanded.contains("async fn thread_create"));
        assert!(expanded.contains("on_thread_create"));
        assert!(
            expanded.contains("self . 0"),
            "unexpected listener receiver: {expanded}"
        );
    }

    #[test]
    fn custom_enum_param_uses_choices_and_from_str() {
        let func: ItemFn = syn::parse_quote! {
            async fn pick(ctx: Context,
                #[param(choices = ["apple", "banana"])] fruit: Fruit,
                #[param(choices = [("Táo", "apple")])] maybe: Option<Fruit>) {}
        };
        let params: Vec<_> = func
            .sig
            .inputs
            .iter()
            .skip(1)
            .map(|arg| match arg {
                FnArg::Typed(arg) => arg,
                _ => unreachable!(),
            })
            .collect();
        let (options, extracts) = slash_params(&params).unwrap();
        assert!(options[0]
            .to_string()
            .contains("SlashParameter :: new :: < String >"));
        assert!(options[1]
            .to_string()
            .contains("SlashParameter :: new :: < Option < String > >"));
        assert!(extracts[0].to_string().contains("FromStr"));
        assert!(extracts[1].to_string().contains("FromStr"));
        let bad: ItemFn = syn::parse_quote! {
            async fn pick(ctx: Context, fruit: Fruit) {}
        };
        let params: Vec<_> = bad
            .sig
            .inputs
            .iter()
            .skip(1)
            .map(|arg| match arg {
                FnArg::Typed(arg) => arg,
                _ => unreachable!(),
            })
            .collect();
        assert!(slash_params(&params).is_err());
    }

    #[test]
    fn event_specs_cover_added_listener_callbacks() {
        let specs = [
            ("on_member_update", 3, "guild_member_update"),
            ("on_thread_create", 2, "thread_create"),
            ("on_thread_delete", 2, "thread_delete"),
            ("on_guild_role_create", 2, "guild_role_create"),
            ("on_guild_role_delete", 2, "guild_role_delete"),
            ("on_invite_create", 2, "invite_create"),
            ("on_invite_delete", 2, "invite_delete"),
        ];

        for (name, arity, expected_method) in specs {
            let spec = event_spec(name, arity, Span::call_site()).unwrap();
            assert_eq!(spec.method, expected_method);
            assert_eq!(spec.args.len(), arity);
        }
        assert!(event_spec("on_member_update", 2, Span::call_site()).is_err());
    }

    #[test]
    fn default_member_permissions_parse_and_validate() {
        assert_eq!(
            parse_default_member_permissions("MANAGE_GUILD").unwrap(),
            ["MANAGE_GUILD"]
        );
        assert_eq!(
            parse_default_member_permissions("MANAGE_GUILD | MANAGE_ROLES | MANAGE_GUILD").unwrap(),
            ["MANAGE_GUILD", "MANAGE_ROLES"]
        );
        let error = parse_default_member_permissions("MANAGE_GULD").unwrap_err();
        assert!(error.contains("MANAGE_GULD"));
        assert!(error.contains("MANAGE_GUILD"));
        assert!(parse_default_member_permissions("").is_err());
        assert!(parse_default_member_permissions("MANAGE_GUILD |").is_err());
        let attrs = parse_cmd_attrs(&quote!(default_member_permissions = "ADMINISTRATOR"));
        assert_eq!(
            attrs.default_member_permissions.as_deref(),
            Some(["ADMINISTRATOR".to_owned()].as_slice())
        );
        let call = default_member_permissions_call(&attrs.default_member_permissions).to_string();
        assert!(call.contains("default_member_permissions"));
        assert!(call.contains("ADMINISTRATOR"));
    }
}
