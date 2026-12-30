//! Structural reader for the text payload used by serialized `.floydc` and `.floyds` files.
//!
//! This deliberately parses only the stable outer header and class directory. The
//! remaining payload contains tagged, length/quote-delimited model data and serialized
//! code elements; it is not treated as source text.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SerializedFileKind {
    Game,
    Save,
    Other(String),
}

impl SerializedFileKind {
    /// Return the user-facing name of this serialized serialized file kind.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Game => "game",
            Self::Save => "save",
            Self::Other(value) => value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassRecord {
    pub index: usize,
    pub name: String,
    pub base_index: i32,
    pub is_abstract: bool,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerializedHeader {
    pub format_version: u32,
    pub serial: String,
    pub kind: SerializedFileKind,
    pub lines_of_code: u64,
    pub declared_class_count: usize,
    pub classes: Vec<ClassRecord>,
    pub total_lines: usize,
}

impl SerializedHeader {
    /// Parse the textual header of a decoded `.floydc` or `.floyds` file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() < 5 {
            return Err(format!(
                "Serialized-Datei ist unvollständig: {} statt mindestens 5 Kopfzeilen",
                lines.len()
            ));
        }
        let format_version = lines[0]
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("ungültige Formatkennung in Zeile 1: {:?}", lines[0]))?;
        let serial = lines[1].to_owned();
        let kind = match lines[2].trim() {
            "game" => SerializedFileKind::Game,
            "save" => SerializedFileKind::Save,
            other => SerializedFileKind::Other(other.to_owned()),
        };
        let lines_of_code = lines[3]
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("ungültige Codezeilen-Angabe in Zeile 4: {:?}", lines[3]))?;
        let declared_class_count = lines[4]
            .trim()
            .parse::<usize>()
            .map_err(|_| format!("ungültige Klassenanzahl in Zeile 5: {:?}", lines[4]))?;

        let mut classes = Vec::with_capacity(declared_class_count);
        for (line_index, raw) in lines.iter().enumerate().skip(5) {
            let Some(record) = parse_class_record(raw, classes.len(), line_index + 1) else {
                continue;
            };
            classes.push(record);
            if classes.len() == declared_class_count {
                break;
            }
        }
        if classes.len() != declared_class_count {
            return Err(format!(
                "Klassenverzeichnis unvollständig: Kopf nennt {declared_class_count}, gefunden wurden {} Datensätze",
                classes.len()
            ));
        }
        for class in &classes {
            if class.base_index >= 0 && class.base_index as usize >= classes.len() {
                return Err(format!(
                    "Klasse {:?} verweist auf ungültige Basisklasse {}",
                    class.name, class.base_index
                ));
            }
        }

        Ok(Self {
            format_version,
            serial,
            kind,
            lines_of_code,
            declared_class_count,
            classes,
            total_lines: lines.len(),
        })
    }

    /// Resolve the base-class name for a class-directory record.
    pub fn base_name(&self, class: &ClassRecord) -> Option<&str> {
        (class.base_index >= 0)
            .then(|| {
                self.classes
                    .get(class.base_index as usize)
                    .map(|base| base.name.as_str())
            })
            .flatten()
    }
}

pub(crate) fn parse_class_record(
    line: &str,
    index: usize,
    line_number: usize,
) -> Option<ClassRecord> {
    let (definition, marker) = line.rsplit_once('!')?;
    let is_abstract = match marker {
        "A" => true,
        "N" => false,
        _ => return None,
    };
    let (name, base) = definition.rsplit_once(':')?;
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let base_index = base.parse::<i32>().ok()?;
    if base_index < -1 {
        return None;
    }
    Some(ClassRecord {
        index,
        name: name.to_owned(),
        base_index,
        is_abstract,
        line: line_number,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_game_class_directory_and_inheritance() {
        let payload =
            "1\n20120215\ngame\n2644\n3\nverbs\nstdobject:-1!A\nstdcreature:0!A\nspieler:1!N\n";
        let header = SerializedHeader::parse(payload).unwrap();
        assert_eq!(header.kind, SerializedFileKind::Game);
        assert_eq!(header.lines_of_code, 2644);
        assert_eq!(header.classes.len(), 3);
        assert_eq!(header.classes[2].name, "spieler");
        assert_eq!(header.base_name(&header.classes[2]), Some("stdcreature"));
        assert!(header.classes[0].is_abstract);
    }

    #[test]
    fn recognizes_save_files() {
        let payload = "1\n20080224\nsave\n1663\n1\nfoo:-1!N\n";
        assert_eq!(
            SerializedHeader::parse(payload).unwrap().kind,
            SerializedFileKind::Save
        );
    }

    #[test]
    fn rejects_wrong_class_count() {
        let payload = "1\nserial\ngame\n10\n2\nfoo:-1!N\n";
        assert!(SerializedHeader::parse(payload)
            .unwrap_err()
            .contains("Klassenverzeichnis unvollständig"));
    }
}
