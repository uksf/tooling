use uksf_patcher::sqfc_ops::rewrite;

fn string(text: &str) -> Vec<u8> {
    let len = text.len();
    let mut out = vec![1, len as u8, (len >> 8) as u8, (len >> 16) as u8];
    out.extend_from_slice(text.as_bytes());
    out
}

fn script(constants: &[Vec<u8>]) -> Vec<u8> {
    let mut out = 1u32.to_le_bytes().to_vec();
    out.extend([2, 1, 0, 3, 0, 0, b'a', b'b', b'c']);
    out.push(0);
    out.extend((constants.len() as u16).to_le_bytes());
    for constant in constants {
        out.extend(constant);
    }
    out.extend([3, 1, 0, 0, 0, 2, 0, 0, 0]);
    out
}

#[test]
fn replaces_whole_string_constants_only() {
    let input = script(&[string("RscCombo"), string("x RscCombo"), vec![3, 1]]);
    let output = rewrite(&input, "RscCombo", "RscXListBox", 1).unwrap();
    assert_eq!(
        output,
        script(&[string("RscXListBox"), string("x RscCombo"), vec![3, 1]])
    );
}

#[test]
fn reports_count_mismatch() {
    let input = script(&[string("a"), string("a")]);
    assert_eq!(
        rewrite(&input, "a", "b", 1).unwrap_err(),
        "sqfc-replace-string expected 1 string constant(s) equal to \"a\", found 2"
    );
    assert!(rewrite(&input, "", "b", 1).is_err());
    assert!(rewrite(b"\x02\0\0\0", "a", "b", 1).is_err());
}

#[test]
fn edits_inside_nested_arrays() {
    let mut array = vec![4];
    array.extend(2u32.to_le_bytes());
    array.extend(string("a"));
    array.extend([2, 0, 0, 128, 63]);
    let mut expected = vec![4];
    expected.extend(2u32.to_le_bytes());
    expected.extend(string("bb"));
    expected.extend([2, 0, 0, 128, 63]);
    let output = rewrite(&script(&[array]), "a", "bb", 1).unwrap();
    assert_eq!(output, script(&[expected]));
}
