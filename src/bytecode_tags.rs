//! Registry of the 100 serialized code-element tags used by the serialized runtime.
//! This is a tag
//! catalogue only; payload decoding is implemented separately per element.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeTag {
    pub tag: &'static str,
    pub class_name: &'static str,
    pub category: &'static str,
}

pub const CODE_TAGS: &[CodeTag] = &[
    CodeTag {
        tag: "ASC",
        class_name: "AddScores",
        category: "statement",
    },
    CodeTag {
        tag: "BOX",
        class_name: "BoxElem",
        category: "statement",
    },
    CodeTag {
        tag: "SCL",
        class_name: "SetColor",
        category: "statement",
    },
    CodeTag {
        tag: "SNO",
        class_name: "SetNoun",
        category: "statement",
    },
    CodeTag {
        tag: "SEP",
        class_name: "SetPlayer",
        category: "statement",
    },
    CodeTag {
        tag: "STI",
        class_name: "SetTime",
        category: "statement",
    },
    CodeTag {
        tag: "SIM",
        class_name: "ShowImage",
        category: "statement",
    },
    CodeTag {
        tag: "SLF",
        class_name: "StatusLineFormat",
        category: "statement",
    },
    CodeTag {
        tag: "WRI",
        class_name: "Write",
        category: "statement",
    },
    CodeTag {
        tag: "BRK",
        class_name: "Break",
        category: "control-flow",
    },
    CodeTag {
        tag: "CAS",
        class_name: "Case",
        category: "control-flow",
    },
    CodeTag {
        tag: "DLO",
        class_name: "DoLoop",
        category: "control-flow",
    },
    CodeTag {
        tag: "LOP",
        class_name: "ForLoop",
        category: "control-flow",
    },
    CodeTag {
        tag: "FET",
        class_name: "Fetch",
        category: "control-flow",
    },
    CodeTag {
        tag: "HLT",
        class_name: "Halt",
        category: "control-flow",
    },
    CodeTag {
        tag: "IFC",
        class_name: "IfStat",
        category: "control-flow",
    },
    CodeTag {
        tag: "QUT",
        class_name: "Quit",
        category: "control-flow",
    },
    CodeTag {
        tag: "RET",
        class_name: "Return",
        category: "control-flow",
    },
    CodeTag {
        tag: "SWI",
        class_name: "SwitchStatement",
        category: "control-flow",
    },
    CodeTag {
        tag: "WHL",
        class_name: "While",
        category: "control-flow",
    },
    CodeTag {
        tag: "ARI",
        class_name: "ArrayInit",
        category: "expression",
    },
    CodeTag {
        tag: "DIR",
        class_name: "DynIndexedVarRef",
        category: "expression",
    },
    CodeTag {
        tag: "DYV",
        class_name: "DynVarRef",
        category: "expression",
    },
    CodeTag {
        tag: "FCL",
        class_name: "FuncCall",
        category: "expression",
    },
    CodeTag {
        tag: "IVR",
        class_name: "IndexedVarRef",
        category: "expression",
    },
    CodeTag {
        tag: "IAV",
        class_name: "IntArrayValue",
        category: "expression",
    },
    CodeTag {
        tag: "IVL",
        class_name: "IntValue",
        category: "expression",
    },
    CodeTag {
        tag: "OAV",
        class_name: "ObjectArrayValue",
        category: "expression",
    },
    CodeTag {
        tag: "OVL",
        class_name: "ObjectValue",
        category: "expression",
    },
    CodeTag {
        tag: "SAV",
        class_name: "StringArrayValue",
        category: "expression",
    },
    CodeTag {
        tag: "SVL",
        class_name: "StringValue",
        category: "expression",
    },
    CodeTag {
        tag: "SBS",
        class_name: "Substitution",
        category: "expression",
    },
    CodeTag {
        tag: "VRF",
        class_name: "VarRef",
        category: "expression",
    },
    CodeTag {
        tag: "AAD",
        class_name: "AssignAddOperator",
        category: "operator",
    },
    CodeTag {
        tag: "ADV",
        class_name: "AssignDivOperator",
        category: "operator",
    },
    CodeTag {
        tag: "AMD",
        class_name: "AssignModOperator",
        category: "operator",
    },
    CodeTag {
        tag: "AML",
        class_name: "AssignMultOperator",
        category: "operator",
    },
    CodeTag {
        tag: "ASS",
        class_name: "AssignOperator",
        category: "operator",
    },
    CodeTag {
        tag: "ASU",
        class_name: "AssignSubOperator",
        category: "operator",
    },
    CodeTag {
        tag: "BWA",
        class_name: "BitwiseAndOperator",
        category: "operator",
    },
    CodeTag {
        tag: "BWO",
        class_name: "BitwiseOrOperator",
        category: "operator",
    },
    CodeTag {
        tag: "DEC",
        class_name: "DecrOperator",
        category: "operator",
    },
    CodeTag {
        tag: "DIV",
        class_name: "DivOperator",
        category: "operator",
    },
    CodeTag {
        tag: "DOT",
        class_name: "DotOperator",
        category: "operator",
    },
    CodeTag {
        tag: "EQU",
        class_name: "EqOperator",
        category: "operator",
    },
    CodeTag {
        tag: "XIF",
        class_name: "ExprIf",
        category: "operator",
    },
    CodeTag {
        tag: "GEQ",
        class_name: "GeOperator",
        category: "operator",
    },
    CodeTag {
        tag: "GTH",
        class_name: "GtOperator",
        category: "operator",
    },
    CodeTag {
        tag: "INC",
        class_name: "IncrOperator",
        category: "operator",
    },
    CodeTag {
        tag: "LEQ",
        class_name: "LeOperator",
        category: "operator",
    },
    CodeTag {
        tag: "LAN",
        class_name: "LogicalAndOperator",
        category: "operator",
    },
    CodeTag {
        tag: "LOR",
        class_name: "LogicalOrOperator",
        category: "operator",
    },
    CodeTag {
        tag: "LSH",
        class_name: "LShiftOperator",
        category: "operator",
    },
    CodeTag {
        tag: "LTH",
        class_name: "LtOperator",
        category: "operator",
    },
    CodeTag {
        tag: "MIN",
        class_name: "MinusOperator",
        category: "operator",
    },
    CodeTag {
        tag: "MOD",
        class_name: "ModOperator",
        category: "operator",
    },
    CodeTag {
        tag: "MUL",
        class_name: "MultOperator",
        category: "operator",
    },
    CodeTag {
        tag: "NEG",
        class_name: "NegOperator",
        category: "operator",
    },
    CodeTag {
        tag: "NEQ",
        class_name: "NEqOperator",
        category: "operator",
    },
    CodeTag {
        tag: "NOT",
        class_name: "NotOperator",
        category: "operator",
    },
    CodeTag {
        tag: "ADD",
        class_name: "PlusOperator",
        category: "operator",
    },
    CodeTag {
        tag: "RSH",
        class_name: "RShiftOperator",
        category: "operator",
    },
    CodeTag {
        tag: "XOR",
        class_name: "XOrOperator",
        category: "operator",
    },
    CodeTag {
        tag: "CNT",
        class_name: "Count",
        category: "system-function",
    },
    CodeTag {
        tag: "FWO",
        class_name: "FirstWord",
        category: "system-function",
    },
    CodeTag {
        tag: "GEN",
        class_name: "Gender",
        category: "system-function",
    },
    CodeTag {
        tag: "GKY",
        class_name: "GetKey",
        category: "system-function",
    },
    CodeTag {
        tag: "GLG",
        class_name: "GetLong",
        category: "system-function",
    },
    CodeTag {
        tag: "GSH",
        class_name: "GetShort",
        category: "system-function",
    },
    CodeTag {
        tag: "GTI",
        class_name: "GetTime",
        category: "system-function",
    },
    CodeTag {
        tag: "GWO",
        class_name: "GetWord",
        category: "system-function",
    },
    CodeTag {
        tag: "HAS",
        class_name: "HasFunction",
        category: "system-function",
    },
    CodeTag {
        tag: "USE",
        class_name: "UsedFunction",
        category: "system-function",
    },
    CodeTag {
        tag: "INF",
        class_name: "InFunction",
        category: "system-function",
    },
    CodeTag {
        tag: "IFS",
        class_name: "IsFirstSecond",
        category: "system-function",
    },
    CodeTag {
        tag: "ICT",
        class_name: "ItemsCount",
        category: "system-function",
    },
    CodeTag {
        tag: "LOC",
        class_name: "LocationFunc",
        category: "system-function",
    },
    CodeTag {
        tag: "MEN",
        class_name: "Menu",
        category: "system-function",
    },
    CodeTag {
        tag: "MVS",
        class_name: "Moves",
        category: "system-function",
    },
    CodeTag {
        tag: "MOV",
        class_name: "Moveto",
        category: "system-function",
    },
    CodeTag {
        tag: "NAM",
        class_name: "NameIndex",
        category: "system-function",
    },
    CodeTag {
        tag: "PLI",
        class_name: "PluralInside",
        category: "system-function",
    },
    CodeTag {
        tag: "PNO",
        class_name: "PNoun",
        category: "system-function",
    },
    CodeTag {
        tag: "RND",
        class_name: "Random",
        category: "system-function",
    },
    CodeTag {
        tag: "RGD",
        class_name: "RegisterDaemon",
        category: "system-function",
    },
    CodeTag {
        tag: "RTI",
        class_name: "RegisterTimer",
        category: "system-function",
    },
    CodeTag {
        tag: "ROO",
        class_name: "RoomFunc",
        category: "system-function",
    },
    CodeTag {
        tag: "SCO",
        class_name: "Scores",
        category: "system-function",
    },
    CodeTag {
        tag: "SER",
        class_name: "SerialFunction",
        category: "system-function",
    },
    CodeTag {
        tag: "SLG",
        class_name: "SetLong",
        category: "system-function",
    },
    CodeTag {
        tag: "SSH",
        class_name: "SetShort",
        category: "system-function",
    },
    CodeTag {
        tag: "SIZ",
        class_name: "Sizeof",
        category: "system-function",
    },
    CodeTag {
        tag: "SPL",
        class_name: "Split",
        category: "system-function",
    },
    CodeTag {
        tag: "SLN",
        class_name: "StrLen",
        category: "system-function",
    },
    CodeTag {
        tag: "SRS",
        class_name: "StrRStr",
        category: "system-function",
    },
    CodeTag {
        tag: "STR",
        class_name: "StrStr",
        category: "system-function",
    },
    CodeTag {
        tag: "SUS",
        class_name: "SubStr",
        category: "system-function",
    },
    CodeTag {
        tag: "SUP",
        class_name: "SuperFunction",
        category: "system-function",
    },
    CodeTag {
        tag: "TOG",
        class_name: "ToggleFunction",
        category: "system-function",
    },
    CodeTag {
        tag: "WTH",
        class_name: "WithFunction",
        category: "system-function",
    },
];

/// Find the serialized serialized code-element description for a three-letter tag.
pub fn find_tag(tag: &str) -> Option<&'static CodeTag> {
    CODE_TAGS.iter().find(|entry| entry.tag == tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_original_javafloyd_tag_table() {
        assert_eq!(CODE_TAGS.len(), 100);
        assert_eq!(find_tag("WRI").unwrap().class_name, "Write");
        assert_eq!(find_tag("IFC").unwrap().category, "control-flow");
        assert!(find_tag("ZZZ").is_none());
    }

    #[test]
    fn all_tags_are_unique_three_character_codes() {
        for (index, tag) in CODE_TAGS.iter().enumerate() {
            assert_eq!(tag.tag.len(), 3);
            assert!(tag.tag.bytes().all(|b| b.is_ascii_uppercase()));
            assert!(!CODE_TAGS[..index].iter().any(|other| other.tag == tag.tag));
        }
    }
}
