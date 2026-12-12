use horizon_datapack::{Function, FunctionError, FunctionRuntime, RecordingSink, ResourceLocation};
use std::collections::BTreeMap;

fn funcs(source: &str) -> Function {
    Function::parse(ResourceLocation::parse("demo:main").unwrap(), source).unwrap()
}

fn maps() -> (
    BTreeMap<ResourceLocation, Function>,
    BTreeMap<ResourceLocation, Vec<String>>,
) {
    let mut functions = BTreeMap::new();
    for (id, source) in [
        (
            "demo:main",
            "# top-level\nsay hello\nfunction demo:child\nfunction #demo:tick\n$say $(msg)\n",
        ),
        ("demo:child", "say child\n"),
        ("demo:tagged", "say tagged\n"),
        ("demo:nested", "say nested\n"),
        ("demo:macro", "$say $(msg)\n"),
        ("demo:recursive", "function demo:recursive\n"),
    ] {
        functions.insert(
            ResourceLocation::parse(id).unwrap(),
            Function::parse(ResourceLocation::parse(id).unwrap(), source).unwrap(),
        );
    }
    let mut tags = BTreeMap::new();
    tags.insert(
        ResourceLocation::parse("demo:tick").unwrap(),
        vec!["demo:tagged".to_string(), "#demo:nested_tag".to_string()],
    );
    tags.insert(
        ResourceLocation::parse("demo:nested_tag").unwrap(),
        vec!["demo:nested".to_string()],
    );
    (functions, tags)
}

#[test]
fn function_calls_tags_and_macros_execute_in_order() {
    let (functions, tags) = maps();
    let runtime = FunctionRuntime::new(&functions, &tags);
    let mut sink = RecordingSink::default();
    let args: BTreeMap<String, String> = [("msg".to_string(), "macro text".to_string())]
        .into_iter()
        .collect();
    let report = runtime
        .run(
            &ResourceLocation::parse("demo:main").unwrap(),
            Some(&args),
            &mut sink,
        )
        .unwrap();
    assert_eq!(
        sink.commands,
        vec![
            "say hello",
            "say child",
            "say tagged",
            "say nested",
            "say macro text"
        ]
    );
    assert_eq!(report.commands, 5);
    assert_eq!(report.functions, 4);
}

#[test]
fn inline_macro_arguments_override_parent_arguments() {
    let (functions, tags) = maps();
    let runtime = FunctionRuntime::new(&functions, &tags);
    let mut sink = RecordingSink::default();
    let args: BTreeMap<String, String> = [("msg".to_string(), "parent".to_string())]
        .into_iter()
        .collect();
    let report = runtime
        .run(
            &ResourceLocation::parse("demo:macro").unwrap(),
            Some(&args),
            &mut sink,
        )
        .unwrap();
    assert_eq!(sink.commands, vec!["say parent"]);
    assert_eq!(report.max_depth, 0);
}

#[test]
fn missing_macros_and_recursion_are_errors() {
    let (functions, tags) = maps();
    let runtime = FunctionRuntime::new(&functions, &tags);
    let mut sink = RecordingSink::default();
    assert!(matches!(
        runtime.run(
            &ResourceLocation::parse("demo:macro").unwrap(),
            None,
            &mut sink
        ),
        Err(FunctionError::MissingMacro(name)) if name == "msg"
    ));
    assert!(matches!(
        runtime.run(
            &ResourceLocation::parse("demo:recursive").unwrap(),
            None,
            &mut sink
        ),
        Err(FunctionError::RecursiveCall(_))
    ));
    assert!(matches!(
        runtime.run(
            &ResourceLocation::parse("demo:missing").unwrap(),
            None,
            &mut sink
        ),
        Err(FunctionError::UnknownFunction(_))
    ));
}

#[test]
fn parser_rejects_placeholders_on_plain_lines() {
    let id = ResourceLocation::parse("demo:bad").unwrap();
    assert!(matches!(
        Function::parse(id, "say $(oops)"),
        Err(FunctionError::Parse { .. })
    ));
    let id = ResourceLocation::parse("demo:bad").unwrap();
    assert!(matches!(
        Function::parse(id, "$say $(unclosed"),
        Err(FunctionError::Parse { .. })
    ));
    let function = funcs("$say $(a) and $(b)");
    assert_eq!(function.lines[0].macros, vec!["a", "b"]);
}
