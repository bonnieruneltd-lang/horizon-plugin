use crate::resource::ResourceLocation;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub id: ResourceLocation,
    pub lines: Vec<FunctionLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionLine {
    pub text: String,
    pub macros: Vec<String>,
}

impl Function {
    pub fn parse(id: ResourceLocation, source: &str) -> Result<Self, FunctionError> {
        let mut lines = Vec::new();
        for (index, raw) in source.lines().enumerate() {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (is_macro, text) = match trimmed.strip_prefix('$') {
                Some(text) => (true, text.trim_start()),
                None => (false, trimmed),
            };
            if !is_macro && text.contains("$(") {
                return Err(FunctionError::Parse {
                    line: index + 1,
                    message: "macro placeholder on a non-macro line".into(),
                });
            }
            let macros = if is_macro {
                let mut names = BTreeSet::new();
                let mut rest = text;
                while let Some(start) = rest.find("$(") {
                    let after = &rest[start + 2..];
                    let Some(end) = after.find(')') else {
                        return Err(FunctionError::Parse {
                            line: index + 1,
                            message: "unclosed macro placeholder".into(),
                        });
                    };
                    let name = &after[..end];
                    if name.is_empty() {
                        return Err(FunctionError::Parse {
                            line: index + 1,
                            message: "empty macro name".into(),
                        });
                    }
                    names.insert(name.to_string());
                    rest = &after[end + 1..];
                }
                names.into_iter().collect()
            } else {
                Vec::new()
            };
            lines.push(FunctionLine {
                text: text.to_string(),
                macros,
            });
        }
        Ok(Self { id, lines })
    }

    fn instantiate(
        line: &FunctionLine,
        args: &BTreeMap<String, String>,
    ) -> Result<String, FunctionError> {
        let mut text = line.text.clone();
        for name in &line.macros {
            let value = args
                .get(name)
                .ok_or_else(|| FunctionError::MissingMacro(name.clone()))?;
            text = text.replace(&format!("$({name})"), value);
        }
        if text.contains("$(") {
            return Err(FunctionError::MissingMacro("unresolved".into()));
        }
        Ok(text)
    }
}

pub trait CommandSink {
    fn execute(&mut self, command: &str) -> Result<(), String>;
}

#[derive(Debug, Default, Clone)]
pub struct RecordingSink {
    pub commands: Vec<String>,
}

impl CommandSink for RecordingSink {
    fn execute(&mut self, command: &str) -> Result<(), String> {
        self.commands.push(command.to_string());
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunReport {
    pub commands: usize,
    pub functions: usize,
    pub max_depth: usize,
}

pub struct FunctionRuntime<'a> {
    functions: &'a BTreeMap<ResourceLocation, Function>,
    tags: &'a BTreeMap<ResourceLocation, Vec<String>>,
    max_depth: usize,
    max_commands: usize,
}

impl<'a> FunctionRuntime<'a> {
    pub fn new(
        functions: &'a BTreeMap<ResourceLocation, Function>,
        tags: &'a BTreeMap<ResourceLocation, Vec<String>>,
    ) -> Self {
        Self {
            functions,
            tags,
            max_depth: 64,
            max_commands: 100_000,
        }
    }

    pub fn with_limits(mut self, max_depth: usize, max_commands: usize) -> Self {
        self.max_depth = max_depth.max(1);
        self.max_commands = max_commands.max(1);
        self
    }

    pub fn run(
        &self,
        id: &ResourceLocation,
        args: Option<&BTreeMap<String, String>>,
        sink: &mut dyn CommandSink,
    ) -> Result<RunReport, FunctionError> {
        let mut report = RunReport::default();
        let mut visiting = BTreeSet::new();
        self.run_function(id, args, sink, 0, &mut report, &mut visiting)?;
        Ok(report)
    }

    fn run_function(
        &self,
        id: &ResourceLocation,
        args: Option<&BTreeMap<String, String>>,
        sink: &mut dyn CommandSink,
        depth: usize,
        report: &mut RunReport,
        visiting: &mut BTreeSet<ResourceLocation>,
    ) -> Result<(), FunctionError> {
        if depth > self.max_depth {
            return Err(FunctionError::RecursionLimit(self.max_depth));
        }
        let function = self
            .functions
            .get(id)
            .ok_or_else(|| FunctionError::UnknownFunction(id.clone()))?;
        if !visiting.insert(id.clone()) {
            return Err(FunctionError::RecursiveCall(id.clone()));
        }
        report.functions += 1;
        report.max_depth = report.max_depth.max(depth);
        let empty = BTreeMap::new();
        let args = args.unwrap_or(&empty);

        for line in &function.lines {
            if report.commands >= self.max_commands {
                return Err(FunctionError::CommandLimit(self.max_commands));
            }
            let command = Function::instantiate(line, args)?;
            if let Some(rest) = command.strip_prefix("function ") {
                let (target, inline_args) = split_call(rest)?;
                let child_args = inline_args.or_else(|| (!args.is_empty()).then(|| args.clone()));
                if let Some(tag) = target.strip_prefix('#') {
                    let tag_id = ResourceLocation::parse(tag)?;
                    self.run_tag(
                        &tag_id,
                        child_args.as_ref(),
                        sink,
                        depth + 1,
                        report,
                        visiting,
                    )?;
                } else {
                    let function_id = ResourceLocation::parse(&target)?;
                    self.run_function(
                        &function_id,
                        child_args.as_ref(),
                        sink,
                        depth + 1,
                        report,
                        visiting,
                    )?;
                }
            } else {
                sink.execute(&command).map_err(FunctionError::Sink)?;
                report.commands += 1;
            }
        }
        visiting.remove(id);
        Ok(())
    }

    fn run_tag(
        &self,
        tag: &ResourceLocation,
        args: Option<&BTreeMap<String, String>>,
        sink: &mut dyn CommandSink,
        depth: usize,
        report: &mut RunReport,
        visiting: &mut BTreeSet<ResourceLocation>,
    ) -> Result<(), FunctionError> {
        if depth > self.max_depth {
            return Err(FunctionError::RecursionLimit(self.max_depth));
        }
        let values = self
            .tags
            .get(tag)
            .ok_or_else(|| FunctionError::UnknownTag(tag.clone()))?;
        if !visiting.insert(tag.clone()) {
            return Err(FunctionError::RecursiveTag(tag.clone()));
        }
        for value in values {
            if let Some(nested) = value.strip_prefix('#') {
                self.run_tag(
                    &ResourceLocation::parse(nested)?,
                    args,
                    sink,
                    depth + 1,
                    report,
                    visiting,
                )?;
            } else {
                self.run_function(
                    &ResourceLocation::parse(value)?,
                    args,
                    sink,
                    depth + 1,
                    report,
                    visiting,
                )?;
            }
        }
        visiting.remove(tag);
        Ok(())
    }
}

fn split_call(rest: &str) -> Result<(String, Option<BTreeMap<String, String>>), FunctionError> {
    let rest = rest.trim();
    let (target, args_text) = match rest.find(char::is_whitespace) {
        Some(index) => (&rest[..index], rest[index..].trim()),
        None => (rest, ""),
    };
    if target.is_empty() {
        return Err(FunctionError::Parse {
            line: 0,
            message: "missing function target".into(),
        });
    }
    if args_text.is_empty() {
        return Ok((target.to_string(), None));
    }
    let value: Value = serde_json::from_str(args_text)
        .map_err(|error| FunctionError::InvalidArguments(error.to_string()))?;
    let object = value
        .as_object()
        .ok_or_else(|| FunctionError::InvalidArguments("arguments must be an object".into()))?;
    let mut args = BTreeMap::new();
    for (key, value) in object {
        let text = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        args.insert(key.clone(), text);
    }
    Ok((target.to_string(), Some(args)))
}

#[derive(Debug, Error)]
pub enum FunctionError {
    #[error("function parse error on line {line}: {message}")]
    Parse { line: usize, message: String },
    #[error("unknown function `{0}`")]
    UnknownFunction(ResourceLocation),
    #[error("unknown function tag `#{0}`")]
    UnknownTag(ResourceLocation),
    #[error("recursive function call `{0}`")]
    RecursiveCall(ResourceLocation),
    #[error("recursive function tag `#{0}`")]
    RecursiveTag(ResourceLocation),
    #[error("missing macro argument `{0}`")]
    MissingMacro(String),
    #[error("invalid function call arguments: {0}")]
    InvalidArguments(String),
    #[error("function recursion limit {0} exceeded")]
    RecursionLimit(usize),
    #[error("function command limit {0} exceeded")]
    CommandLimit(usize),
    #[error("command sink failed: {0}")]
    Sink(String),
    #[error(transparent)]
    Resource(#[from] crate::resource::ResourceError),
}
