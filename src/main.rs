extern crate regex;
use annotate_snippets::renderer::OutputTheme;

use regex::Regex;
use serde::{Deserialize, Serialize};

use annotate_snippets::{AnnotationKind, Group, Level, Patch, Renderer, Snippet};
use std::collections::HashMap;
use std::fs::{self};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio, exit};
use std::sync::{Arc, Mutex};

#[derive(Debug, Serialize, Deserialize, Clone)]
struct Diagnostic {
    message: String,
    code: Option<Code>,
    level: String,
    spans: Vec<Span>,
    children: Vec<Diagnostic>,
    rendered: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct Code {
    code: String,
    explanation: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct Span {
    file_name: String,
    byte_start: u32,
    byte_end: u32,
    line_start: usize,
    line_end: usize,
    column_start: usize,
    column_end: usize,
    is_primary: bool,
    text: Vec<Text>,
    label: Option<String>,
    suggested_replacement: Option<String>,
    suggestion_applicability: Option<String>,
    expansion: Option<Box<Expansion>>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct Text {
    text: String,
    highlight_start: usize,
    highlight_end: usize,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct Expansion {
    span: Box<Span>,
    macro_decl_name: String,
    def_site_span: Option<Box<Span>>,
}
struct TranslationRule {
    regex: Regex,
    template_ja: String,
}

#[derive(Debug, Deserialize)]
struct RuleSource {
    regex: String,
    template_ja: String,
}

#[derive(Debug, Deserialize)]
struct RulesSection {
    rules: Vec<RuleSource>,
}

const RULES_TOML: &str = include_str!("rules.toml");
const EXPLAIN_TOML: &str = include_str!("explain.toml");

fn setup_translation_file() {
    if let Some(config_dir) = dirs::config_dir() {
        let config_path = config_dir.join("rustc-ja");
        let rules_file_path = config_path.join("rules.toml");
        let explain_file_path = config_path.join("explain.toml");

        if !rules_file_path.exists() {
            if !config_path.exists() {
                fs::create_dir_all(&config_path).expect("Failed to create config directory");
            }

            fs::write(rules_file_path, RULES_TOML).expect("Failed to write rules file");
            fs::write(explain_file_path, EXPLAIN_TOML).expect("Failed to write explain file");
        }
    }
}

fn load_rules_from_toml()
-> Result<HashMap<String, Vec<TranslationRule>>, Box<dyn std::error::Error>> {
    let toml_content = dirs::config_dir()
        .map(|config_dir| config_dir.join("rustc-ja").join("rules.toml"))
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_else(|| RULES_TOML.to_string());

    let source_map: HashMap<String, RulesSection> = toml::from_str(&toml_content)?;

    let final_rules = source_map
        .into_iter()
        .map(|(key, section)| {
            let rules = section
                .rules
                .into_iter()
                .map(|source| {
                    Ok(TranslationRule {
                        regex: Regex::new(&source.regex)?,
                        template_ja: source.template_ja,
                    })
                })
                .collect::<Result<Vec<TranslationRule>, Box<dyn std::error::Error>>>()?;
            Ok((key, rules))
        })
        .collect::<Result<HashMap<_, _>, Box<dyn std::error::Error>>>()?;

    Ok(final_rules)
}

fn get_rules() -> HashMap<String, Vec<TranslationRule>> {
    load_rules_from_toml().unwrap()
}

fn translate_text(text: &str, rules: &[&TranslationRule]) -> String {
    let mut result = text.to_string();
    for rule in rules {
        if let Some(captures) = rule.regex.captures(&result) {
            let mut translated = rule.template_ja.to_string();
            for (i, captured_match) in captures.iter().skip(1).enumerate() {
                if let Some(m) = captured_match {
                    translated = translated.replace(&format!("{{{}}}", i), m);
                }
            }
            result = rule.regex.replace(&result, translated.as_str()).to_string();
        }
    }
    result
}

fn translate_diagnostic(diagnostic: &mut Diagnostic, rules: &[&TranslationRule]) {
    diagnostic.message = translate_text(&diagnostic.message, rules);
    for span in &mut diagnostic.spans {
        if let Some(label) = &mut span.label {
            *label = translate_text(label, rules);
        }
        for text_item in &mut span.text {
            text_item.text = translate_text(&text_item.text, rules);
        }
    }
    for child in &mut diagnostic.children {
        translate_diagnostic(child, rules);
    }
}

fn populate_source_cache(spans: &[Span], source_cache: &mut HashMap<String, Arc<String>>) {
    for span in spans {
        let file_name = &span.file_name;
        if !source_cache.contains_key(file_name) {
            match fs::read_to_string(file_name) {
                Ok(content) => {
                    source_cache.insert(file_name.clone(), Arc::new(content));
                }
                Err(_) => {
                    if !span.text.is_empty() {
                        let text_content = span
                            .text
                            .iter()
                            .map(|t| t.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        source_cache.insert(file_name.clone(), Arc::new(text_content));
                    }
                }
            }
        }
    }
}

fn add_snippets_and_suggestions<'a>(
    mut group: Group<'a>,
    spans: &'a [Span],
    source_cache: &'a HashMap<String, Arc<String>>,
) -> Group<'a> {
    if spans.is_empty() {
        return group;
    }

    let mut spans_by_file: HashMap<&str, Vec<&'a Span>> = HashMap::new();
    for span in spans {
        spans_by_file.entry(&span.file_name).or_default().push(span);
    }

    let mut file_names: Vec<&str> = spans_by_file.keys().cloned().collect();
    file_names.sort();

    for file_name in file_names {
        let spans_in_file = spans_by_file.get(file_name).unwrap();

        if let Some(source_arc) = source_cache.get(file_name) {
            let regular_spans: Vec<&'a Span> = spans_in_file
                .iter()
                .filter(|s| s.suggested_replacement.is_none())
                .cloned()
                .collect();

            if !regular_spans.is_empty() {
                let mut snippet = Snippet::source(source_arc.as_ref())
                    .path(file_name)
                    .line_start(1);

                for span in regular_spans {
                    let annotation_kind = if span.is_primary {
                        AnnotationKind::Primary
                    } else {
                        AnnotationKind::Context
                    };
                    let mut annotation =
                        annotation_kind.span(span.byte_start as usize..span.byte_end as usize);
                    if let Some(label) = &span.label {
                        if !label.is_empty() {
                            annotation = annotation.label(label);
                        }
                    }
                    snippet = snippet.annotation(annotation);
                }
                group = group.element(snippet);
            }

            let suggestion_spans: Vec<&'a Span> = spans_in_file
                .iter()
                .filter(|s| s.suggested_replacement.is_some())
                .cloned()
                .collect();

            for span in suggestion_spans {
                if let Some(suggestion) = &span.suggested_replacement {
                    let patch_snippet = Snippet::source(source_arc.as_ref())
                        .path(file_name)
                        .line_start(1)
                        .patch(Patch::new(
                            span.byte_start as usize..span.byte_end as usize,
                            suggestion.clone(),
                        ));
                    group = group.element(patch_snippet);
                }
            }
        }
    }
    group
}

fn rebuild_rendered(
    diagnostic: &Diagnostic,
    source_cache: &mut HashMap<String, Arc<String>>,
) -> Option<String> {
    fn collect_and_cache_all_spans(
        diagnostic: &Diagnostic,
        source_cache: &mut HashMap<String, Arc<String>>,
    ) {
        populate_source_cache(&diagnostic.spans, source_cache);
        for child in &diagnostic.children {
            collect_and_cache_all_spans(child, source_cache);
        }
    }

    collect_and_cache_all_spans(diagnostic, source_cache);

    fn diagnostic_to_group<'a>(
        diagnostic: &'a Diagnostic,
        source_cache: &'a HashMap<String, Arc<String>>,
    ) -> Group<'a> {
        let level = match diagnostic.level.as_str() {
            "error" | "error: internal compiler error" => Level::ERROR,
            "warning" => Level::WARNING,
            "note" => Level::NOTE,
            "help" => Level::HELP,
            _ => Level::INFO,
        };

        let mut title = level.title(&diagnostic.message);
        if let Some(code) = &diagnostic.code {
            title = title.id(&code.code);
        }

        let mut group = Group::with_title(title);

        group = add_snippets_and_suggestions(group, &diagnostic.spans, source_cache);

        group
    }

    fn collect_all_groups<'a>(
        diagnostic: &'a Diagnostic,
        source_cache: &'a HashMap<String, Arc<String>>,
        groups: &mut Vec<Group<'a>>,
    ) {
        groups.push(diagnostic_to_group(diagnostic, source_cache));

        for child in &diagnostic.children {
            collect_all_groups(child, source_cache, groups);
        }
    }

    let mut groups = Vec::new();
    collect_all_groups(diagnostic, source_cache, &mut groups);

    let renderer = Renderer::styled().theme(OutputTheme::Unicode);
    Some(renderer.render(&groups))
}

fn process_diagnostic(
    mut diagnostic: Diagnostic,
    rules: &HashMap<String, Vec<TranslationRule>>,
    source_cache: &mut HashMap<String, Arc<String>>,
) -> Diagnostic {
    let combined_rules = rules
        .iter()
        .filter(|(key, _)| {
            **key == "generic" || diagnostic.code.as_ref().is_some_and(|f| &f.code == *key)
        })
        .flat_map(|(_, rule)| rule)
        .collect::<Vec<_>>();
    translate_diagnostic(&mut diagnostic, &combined_rules);

    if diagnostic.rendered.is_some() {
        if let Some(rendered) = rebuild_rendered(&diagnostic, source_cache) {
            diagnostic.rendered = Some(rendered);
        } else {
            diagnostic.rendered = Some(diagnostic.message.clone());
        }
    }

    diagnostic
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    setup_translation_file();

    let args = std::env::args().collect::<Vec<_>>();
    let mut command = {
        let mut cmd = Command::new(&args[0]);
        cmd.args(&args[1..])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    };

    let mut child = command.spawn()?;
    let rules = Arc::new(get_rules());

    let source_cache = Arc::new(Mutex::new(HashMap::<String, Arc<String>>::new()));

    let stdout_handle = if let Some(stdout) = child.stdout.take() {
        let rules = Arc::clone(&rules);
        let source_cache = Arc::clone(&source_cache);
        let handle = std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(diagnostic) = serde_json::from_str::<Diagnostic>(&line) {
                    let mut cache = source_cache.lock().unwrap();
                    let json =
                        serde_json::to_string(&process_diagnostic(diagnostic, &rules, &mut cache))
                            .unwrap();
                    println!("{}", json);
                } else {
                    println!("{}", line);
                }
            }
        });
        Some(handle)
    } else {
        None
    };

    let stderr_handle = if let Some(stderr) = child.stderr.take() {
        let rules = Arc::clone(&rules);
        let source_cache = Arc::clone(&source_cache);
        let handle = std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(diagnostic) = serde_json::from_str::<Diagnostic>(&line) {
                    let mut cache = source_cache.lock().unwrap();
                    let json =
                        serde_json::to_string(&process_diagnostic(diagnostic, &rules, &mut cache))
                            .unwrap();
                    eprintln!("{}", json);
                } else {
                    eprintln!("{}", line);
                }
            }
        });
        Some(handle)
    } else {
        None
    };

    if let Some(handle) = stdout_handle {
        handle.join().unwrap();
    }

    if let Some(handle) = stderr_handle {
        handle.join().unwrap();
    }

    let status = child.wait()?;
    if !status.success() {
        exit(status.code().unwrap_or(1));
    }

    Ok(())
}
