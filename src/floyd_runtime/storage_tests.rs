use super::*;

type Groups = [Vec<String>; 6];

fn groups(families: [&[&str]; 6]) -> Groups {
    families.map(|names| names.iter().map(|name| (*name).to_owned()).collect())
}

fn configured(
    globals: &Groups,
    classes: &[Groups],
    functions: &[Groups],
    bases: Vec<i32>,
) -> FloydRuntime<'static> {
    let variables = std::iter::once(globals)
        .chain(classes)
        .chain(functions)
        .flat_map(|groups| groups.iter())
        .flat_map(|group| group.iter())
        .filter(|name| !name.starts_with('#'))
        .cloned()
        .collect();
    let references = Box::leak(Box::new(ReferenceTables {
        variables,
        classes: (0..classes.len()).map(|id| format!("Class{id}")).collect(),
        functions: (0..functions.len())
            .map(|id| format!("Function{id}"))
            .collect(),
    }));
    let mut runtime = FloydRuntime::new(references);
    runtime.declare_groups(globals).unwrap();
    runtime.install_class_objects(&references.classes);
    runtime.set_class_bases(bases);
    runtime
        .configure_variable_storage(
            globals,
            &classes.iter().collect::<Vec<_>>(),
            &functions.iter().collect::<Vec<_>>(),
        )
        .unwrap();
    runtime
}

fn var(id: i32) -> CodeNode {
    CodeNode::VariableRef(format!("variable {id}"))
}
fn dynamic(id: i32, function: i32) -> CodeNode {
    CodeNode::DynamicVariable {
        variable_id: id,
        function_id: function,
    }
}
fn field(object: i32, name: &str) -> CodeNode {
    CodeNode::Operator {
        tag: "DOT".into(),
        left: Box::new(CodeNode::Object(object)),
        right: Box::new(CodeNode::VariableRef(format!("name {name}"))),
    }
}
fn assign(left: CodeNode, right: CodeNode) -> CodeNode {
    CodeNode::Assign {
        left: Box::new(left),
        right: Box::new(right),
    }
}
fn add(left: CodeNode, right: CodeNode) -> CodeNode {
    CodeNode::Operator {
        tag: "ADD".into(),
        left: Box::new(left),
        right: Box::new(right),
    }
}
fn ret(value: CodeNode) -> CodeNode {
    CodeNode::Return {
        expression: Some(Box::new(value)),
        result_variable: None,
    }
}
fn call(object: i32, name: &str, parameters: Vec<CodeNode>) -> CodeNode {
    CodeNode::Operator {
        tag: "DOT".into(),
        left: Box::new(CodeNode::Object(object)),
        right: Box::new(CodeNode::FunctionCall {
            name: name.into(),
            parameters,
            function: None,
            object: None,
            caller: None,
        }),
    }
}
fn method(
    runtime: &mut FloydRuntime<'_>,
    class: i32,
    id: i32,
    name: &str,
    body: Vec<CodeNode>,
    params: Vec<i32>,
    locals: &Groups,
) {
    runtime.register_method(class, name, body.clone(), params.clone(), locals.clone());
    runtime.set_method_function_id(class, name, id);
    runtime.register_function_with_id_and_groups(id, name, body, params, locals.clone());
}

#[test]
fn global_local_and_unrelated_object_fields_with_identical_names_are_isolated() {
    let globals = groups([&["value"], &[], &[], &[], &[], &[]]);
    let fields = globals.clone();
    let locals = groups([&["value"], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(
        &globals,
        &[fields.clone(), fields],
        &[locals.clone(), locals.clone()],
        vec![-1, -1],
    );
    // V0 global; V1/V2 fields; V3/V5 locals; V4/V6 this.
    runtime.assign(&var(0), Value::Int(100)).unwrap();
    runtime.assign(&field(0, "value"), Value::Int(10)).unwrap();
    runtime.assign(&field(1, "value"), Value::Int(20)).unwrap();
    for (class, field_id, local_id) in [(0, 1, 3), (1, 2, 5)] {
        method(
            &mut runtime,
            class,
            class,
            "next",
            vec![
                assign(var(local_id), CodeNode::Integer(999)),
                assign(
                    dynamic(field_id, class),
                    add(dynamic(field_id, class), CodeNode::Integer(1)),
                ),
                ret(add(dynamic(field_id, class), var(0))),
            ],
            vec![],
            &locals,
        );
    }
    assert_eq!(
        runtime.call_method(0, "next", vec![], Some(0)).unwrap(),
        Value::Int(111)
    );
    assert_eq!(
        runtime.call_method(1, "next", vec![], Some(1)).unwrap(),
        Value::Int(121)
    );
    assert_eq!(
        runtime.call_method(0, "next", vec![], Some(0)).unwrap(),
        Value::Int(112)
    );
    assert_eq!(runtime.read_variable(&var(0)).unwrap(), Value::Int(100));
    assert_eq!(runtime.read_variable(&var(1)).unwrap(), Value::Int(12));
    assert_eq!(runtime.read_variable(&var(2)).unwrap(), Value::Int(21));
    assert!(runtime.frames.is_empty());
}

#[test]
fn inherited_slots_include_placeholders_and_all_six_field_families() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let fields = groups([
        &["count"],
        &["label"],
        &["link"],
        &["ints"],
        &["texts"],
        &["links"],
    ]);
    let inherited = groups([&["#"], &["#"], &["#"], &["#"], &["#"], &["#"]]);
    let locals = groups([&[], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(
        &globals,
        &[fields.clone(), inherited, fields],
        &[locals.clone()],
        vec![-1, 0, -1],
    );
    let values = [
        ("count", Value::Int(7)),
        ("label", Value::String("child".into())),
        ("link", Value::Object(Some(2))),
        ("ints", Value::IntArray(vec![10, 20])),
        ("texts", Value::StringArray(vec!["a".into(), "b".into()])),
        ("links", Value::ObjectArray(vec![Some(0), Some(2)])),
    ];
    for (name, value) in &values {
        runtime.assign(&field(1, name), value.clone()).unwrap();
        assert_eq!(runtime.eval(&field(1, name)).unwrap(), *value);
        assert_ne!(runtime.eval(&field(0, name)).unwrap(), *value);
        assert_ne!(runtime.eval(&field(2, name)).unwrap(), *value);
    }
    // Inherited dynamic fields use the child object's storage, not Class0.
    method(
        &mut runtime,
        0,
        0,
        "count",
        vec![ret(dynamic(0, 0))],
        vec![],
        &locals,
    );
    assert_eq!(
        runtime.call_method(1, "count", vec![], Some(1)).unwrap(),
        Value::Int(7)
    );
    for (id, name, expected) in [
        (3, "ints", Value::Int(20)),
        (4, "texts", Value::String("b".into())),
        (5, "links", Value::Object(Some(2))),
    ] {
        let member = CodeNode::IndexedVariable {
            position: 1,
            index: None,
            variable: format!("name {name}"),
        };
        assert_eq!(
            runtime.eval_dot(&CodeNode::Object(1), &member).unwrap(),
            expected
        );
        let body = vec![ret(CodeNode::DynamicIndexedVariable {
            variable_id: id,
            function_id: 0,
            position: -1,
            index: Some(Box::new(CodeNode::Integer(1))),
            variable: format!("variable {id}"),
        })];
        method(&mut runtime, 0, 0, "element", body, vec![], &locals);
        assert_eq!(
            runtime.call_method(1, "element", vec![], Some(1)).unwrap(),
            expected
        );
    }
}

#[test]
fn nested_method_writes_are_visible_immediately_and_not_overwritten_on_return() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let fields = groups([&["counter"], &[], &[], &[], &[], &[]]);
    let outer = groups([&["counter"], &[], &["this"], &[], &[], &[]]);
    let inner = groups([&[], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(
        &globals,
        &[fields],
        &[outer.clone(), inner.clone()],
        vec![-1],
    );
    // V0 field; V1 outer local counter; V2 outer this; V3 inner this.
    method(
        &mut runtime,
        0,
        1,
        "inner",
        vec![assign(dynamic(0, 1), CodeNode::Integer(7))],
        vec![],
        &inner,
    );
    method(
        &mut runtime,
        0,
        0,
        "outer",
        vec![
            assign(var(1), CodeNode::Integer(5)),
            call(0, "inner", vec![]),
            ret(add(dynamic(0, 0), var(1))),
        ],
        vec![],
        &outer,
    );
    assert_eq!(
        runtime.call_method(0, "outer", vec![], Some(0)).unwrap(),
        Value::Int(12)
    );
    assert_eq!(runtime.eval(&field(0, "counter")).unwrap(), Value::Int(7));
}

#[test]
fn recursive_inherited_method_uses_innermost_matching_function_frame() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let fields = groups([&["counter"], &[], &[], &[], &[], &[]]);
    let child = groups([&["#"], &[], &[], &[], &[], &[]]);
    let locals = groups([&["n"], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(&globals, &[fields, child], &[locals.clone()], vec![-1, 0]);
    method(
        &mut runtime,
        0,
        0,
        "recursive",
        vec![
            CodeNode::If {
                condition: Box::new(CodeNode::Operator {
                    tag: "GTH".into(),
                    left: Box::new(var(1)),
                    right: Box::new(CodeNode::Integer(0)),
                }),
                then_body: vec![call(
                    1,
                    "recursive",
                    vec![CodeNode::Operator {
                        tag: "MIN".into(),
                        left: Box::new(var(1)),
                        right: Box::new(CodeNode::Integer(1)),
                    }],
                )],
                else_body: None,
            },
            assign(dynamic(0, 0), add(dynamic(0, 0), var(1))),
            ret(add(dynamic(0, 0), var(1))),
        ],
        vec![1],
        &locals,
    );
    assert_eq!(
        runtime
            .call_method(0, "recursive", vec![Value::Int(2)], Some(0))
            .unwrap(),
        Value::Int(4)
    );
    assert_eq!(runtime.eval(&field(0, "counter")).unwrap(), Value::Int(2));
    assert_eq!(runtime.eval(&field(1, "counter")).unwrap(), Value::Int(1));
    assert!(runtime.frames.is_empty());
    assert_eq!(runtime.current_object, None);
}

#[test]
fn dynamic_arrays_and_compound_index_updates_use_one_evaluated_target() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let fields = groups([&["index"], &[], &[], &["values"], &[], &[]]);
    let locals = groups([&[], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(&globals, &[fields], &[locals.clone()], vec![-1]);
    method(
        &mut runtime,
        0,
        0,
        "update",
        vec![
            CodeNode::ArrayInit {
                variable: Box::new(dynamic(1, 0)),
                size: Box::new(CodeNode::Integer(2)),
            },
            CodeNode::Operator {
                tag: "AAD".into(),
                left: Box::new(CodeNode::DynamicIndexedVariable {
                    variable_id: 1,
                    function_id: 0,
                    position: -1,
                    index: Some(Box::new(CodeNode::Increment {
                        post: true,
                        operand: Box::new(dynamic(0, 0)),
                    })),
                    variable: "variable 1".into(),
                }),
                right: Box::new(CodeNode::Integer(7)),
            },
        ],
        vec![],
        &locals,
    );
    runtime.call_method(0, "update", vec![], Some(0)).unwrap();
    assert_eq!(runtime.eval(&field(0, "index")).unwrap(), Value::Int(1));
    assert_eq!(
        runtime.eval(&field(0, "values")).unwrap(),
        Value::IntArray(vec![7, 0])
    );
    let explicit = CodeNode::Operator {
        tag: "DOT".into(),
        left: Box::new(CodeNode::Object(0)),
        right: Box::new(CodeNode::IndexedVariable {
            position: -1,
            index: Some(Box::new(CodeNode::Integer(1))),
            variable: "name values".into(),
        }),
    };
    runtime.assign(&explicit, Value::Int(9)).unwrap();
    assert_eq!(runtime.eval(&explicit).unwrap(), Value::Int(9));
}

#[test]
fn field_errors_are_typed_and_leave_no_active_frame_or_receiver() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let fields = groups([&["counter"], &[], &[], &[], &[], &[]]);
    let locals = groups([&[], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(&globals, &[fields], &[locals.clone()], vec![-1]);
    method(
        &mut runtime,
        0,
        0,
        "bad",
        vec![assign(
            dynamic(0, 0),
            CodeNode::String("not an integer".into()),
        )],
        vec![],
        &locals,
    );
    assert!(runtime.call_method(0, "bad", vec![], Some(0)).is_err());
    assert_eq!(runtime.eval(&field(0, "counter")).unwrap(), Value::Int(0));
    assert!(runtime.eval(&field(0, "unknown")).is_err());
    assert!(runtime.eval(&dynamic(0, 0)).is_err());
    assert!(runtime.frames.is_empty());
    assert_eq!(runtime.current_object, None);
    assert_eq!(runtime.environment.scope_depth(), 1);
}

#[test]
fn all_six_dynamic_field_types_are_written_to_the_receiver_not_the_base() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let fields = groups([&["i"], &["s"], &["o"], &["ia"], &["sa"], &["oa"]]);
    let child = groups([&["#"], &["#"], &["#"], &["#"], &["#"], &["#"]]);
    let locals = groups([
        &["arg_i"],
        &["arg_s"],
        &["this", "arg_o"],
        &["arg_ia"],
        &["arg_sa"],
        &["arg_oa"],
    ]);
    let mut runtime = configured(&globals, &[fields, child], &[locals.clone()], vec![-1, 0]);
    let params = vec![6, 7, 9, 10, 11, 12];
    let mut body = params
        .iter()
        .enumerate()
        .map(|(id, param)| assign(dynamic(id as i32, 0), var(*param)))
        .collect::<Vec<_>>();
    for (id, value) in [
        (3, CodeNode::Integer(42)),
        (4, CodeNode::String("updated".into())),
        (5, CodeNode::Object(1)),
    ] {
        body.push(assign(
            CodeNode::DynamicIndexedVariable {
                variable_id: id,
                function_id: 0,
                position: 1,
                index: None,
                variable: format!("variable {id}"),
            },
            value,
        ));
    }
    method(&mut runtime, 0, 0, "store", body, params, &locals);
    runtime
        .call_method(
            1,
            "store",
            vec![
                Value::Int(7),
                Value::String("label".into()),
                Value::Object(Some(0)),
                Value::IntArray(vec![1, 2]),
                Value::StringArray(vec!["a".into(), "b".into()]),
                Value::ObjectArray(vec![Some(0), None]),
            ],
            Some(1),
        )
        .unwrap();
    for (name, value) in [
        ("i", Value::Int(7)),
        ("s", Value::String("label".into())),
        ("o", Value::Object(Some(0))),
        ("ia", Value::IntArray(vec![1, 42])),
        ("sa", Value::StringArray(vec!["a".into(), "updated".into()])),
        ("oa", Value::ObjectArray(vec![Some(0), Some(1)])),
    ] {
        assert_eq!(runtime.eval(&field(1, name)).unwrap(), value);
        assert_ne!(runtime.eval(&field(0, name)).unwrap(), value);
    }
}

#[test]
fn explicit_and_static_references_keep_their_own_owner_and_function_link() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let fields = groups([&["value"], &[], &[], &[], &[], &[]]);
    let locals = groups([&[], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(
        &globals,
        &[fields.clone(), fields],
        &[locals.clone(), locals.clone()],
        vec![-1, -1],
    );
    method(
        &mut runtime,
        1,
        1,
        "inner",
        vec![
            // F0 is still active, but its receiver is not current_object (Class1).
            assign(dynamic(0, 0), CodeNode::Integer(8)),
            assign(dynamic(1, 1), CodeNode::Integer(3)),
        ],
        vec![],
        &locals,
    );
    method(
        &mut runtime,
        0,
        0,
        "outer",
        vec![call(1, "inner", vec![]), ret(dynamic(0, 0))],
        vec![],
        &locals,
    );
    assert_eq!(
        runtime.call_method(0, "outer", vec![], Some(0)).unwrap(),
        Value::Int(8)
    );
    assert_eq!(runtime.eval(&var(1)).unwrap(), Value::Int(3));
    // A numeric non-dynamic class reference remains bound to its declaration.
    runtime.current_object = Some(1);
    runtime.assign(&var(0), Value::Int(99)).unwrap();
    assert_eq!(runtime.eval(&field(0, "value")).unwrap(), Value::Int(99));
    assert_eq!(runtime.eval(&field(1, "value")).unwrap(), Value::Int(3));
}

#[test]
fn named_fields_resolve_the_slot_on_the_target_class_not_by_global_name() {
    let globals = groups([&[], &[], &[], &[], &[], &[]]);
    let base = groups([&["base"], &[], &[], &[], &[], &[]]);
    let child = groups([&["#", "extra"], &[], &[], &[], &[], &[]]);
    let other = groups([&["extra"], &[], &[], &[], &[], &[]]);
    let mut runtime = configured(&globals, &[base, child, other], &[], vec![-1, 0, -1]);
    runtime.assign(&field(1, "base"), Value::Int(5)).unwrap();
    runtime.assign(&field(1, "extra"), Value::Int(6)).unwrap();
    runtime.assign(&field(2, "extra"), Value::Int(7)).unwrap();
    assert_eq!(runtime.eval(&field(0, "base")).unwrap(), Value::Int(0));
    assert_eq!(runtime.eval(&field(1, "base")).unwrap(), Value::Int(5));
    assert_eq!(runtime.eval(&field(1, "extra")).unwrap(), Value::Int(6));
    assert_eq!(runtime.eval(&field(2, "extra")).unwrap(), Value::Int(7));
}

#[test]
fn identical_names_may_have_different_types_in_different_storage_owners() {
    let globals = groups([&["shared"], &[], &[], &[], &[], &[]]);
    let text = groups([&[], &["shared"], &[], &[], &[], &[]]);
    let object = groups([&[], &[], &["shared"], &[], &[], &[]]);
    let mut runtime = configured(&globals, &[text, object], &[], vec![-1, -1]);
    runtime.assign(&var(0), Value::Int(100)).unwrap();
    runtime
        .assign(&var(1), Value::String("text".into()))
        .unwrap();
    runtime.assign(&var(2), Value::Object(Some(0))).unwrap();
    assert_eq!(runtime.eval(&var(0)).unwrap(), Value::Int(100));
    assert_eq!(
        runtime.eval(&field(0, "shared")).unwrap(),
        Value::String("text".into())
    );
    assert_eq!(
        runtime.eval(&field(1, "shared")).unwrap(),
        Value::Object(Some(0))
    );
    assert!(runtime.assign(&field(0, "shared"), Value::Int(5)).is_err());
}

#[test]
fn serialized_locals_start_fresh_and_bad_parameter_binding_unwinds_typed_frame() {
    let empty = groups([&[], &[], &[], &[], &[], &[]]);
    let locals = groups([&["counter"], &[], &["this"], &[], &[], &[]]);
    let mut runtime = configured(&empty, &[empty.clone()], &[locals.clone()], vec![-1]);
    method(
        &mut runtime,
        0,
        0,
        "next",
        vec![
            CodeNode::Increment {
                post: false,
                operand: Box::new(var(0)),
            },
            ret(var(0)),
        ],
        vec![],
        &locals,
    );
    for _ in 0..3 {
        assert_eq!(
            runtime.call_method(0, "next", vec![], Some(0)).unwrap(),
            Value::Int(1)
        );
    }
    assert!(runtime.world.objects[0].fields.is_empty());
    method(
        &mut runtime,
        0,
        0,
        "bad_parameter",
        vec![],
        vec![0],
        &locals,
    );
    assert!(runtime
        .call_method(
            0,
            "bad_parameter",
            vec![Value::String("wrong".into())],
            Some(0)
        )
        .is_err());
    assert!(runtime.frames.is_empty());
    assert_eq!(runtime.current_object, None);
    assert_eq!(runtime.environment.scope_depth(), 1);
}
