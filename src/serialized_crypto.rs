//! Reader for the serialized `.floydc` / `.floyds` encrypted text format.
//! The original Java implementation uses a repeating additive byte key.
const FORMAT_KEY: &[u8] = b"raimund+oliver";

/// Decode the additive byte encoding used by serialized Floyd files.
///
/// The returned text is the serialized serialized model, not executable Floyd
/// source code.
pub fn decode(bytes: &[u8]) -> Result<String, String> {
    if FORMAT_KEY.is_empty() {
        return Err("interner Fehler: leerer Serialized-Schlüssel".into());
    }
    let decoded: Vec<u8> = bytes
        .iter()
        .enumerate()
        .map(|(index, byte)| {
            let offset = FORMAT_KEY[index % FORMAT_KEY.len()];
            byte.wrapping_sub(offset)
        })
        .collect();
    String::from_utf8(decoded)
        .map_err(|error| format!("entschlüsselte Datei ist kein gültiges UTF-8: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_javafloyd_serialized_header() {
        // Header bytes from a serialized `.floydc` resource.
        let encrypted = [
            163, 107, 155, 157, 166, 160, 148, 92, 161, 158, 115, 221, 198, 223, 215, 107, 155,
            157, 168, 166,
        ];
        assert_eq!(decode(&encrypted).unwrap(), "1\n20120122\ngame\n2038");
    }
}
