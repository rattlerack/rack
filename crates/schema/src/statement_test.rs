use crate::{AuthorsWord, ProvedPoint, Statement};

const DIGEST: &str = "47a7c779112d68ae42ff6e48a19e32a5f61fd5bd9fc8f3b16405a64217b4a664";

fn whole() -> String {
    format!("schema = 1\narchive = \"{DIGEST}\"\nsummary = \"It ends.\"\nnot-proved = [\"Its time.\"]\n\n[[proved]]\nfunctions = [\"Jar::load\", \"f\"]\nsays = \"The limit stays.\"\n\n[author]\nagreed = \"2027-01-31\"\nlink = \"https://example.com/a\"\nadds = \"I like it.\"\n")
}

#[test]
fn a_statement_reads_with_all_its_fields() {
    let s = Statement::parse(whole().as_bytes()).unwrap();
    let word = AuthorsWord { agreed: "2027-01-31".into(), link: Some("https://example.com/a".into()), adds: Some("I like it.".into()) };
    let point = ProvedPoint { functions: vec!["Jar::load".into(), "f".into()], says: "The limit stays.".into() };
    assert_eq!(s, Statement { archive: DIGEST.into(), summary: "It ends.".into(), proved: vec![point], not_proved: vec!["Its time.".into()], author: Some(word) });
    assert_eq!(s.named(), ["Jar::load", "f"]);
    // A crate of which safety alone is proved has no point, and one of the registry's own no author's word.
    let (short, _) = whole().split_once("\n[[proved]]").map(|(a, b)| (a.to_string(), b.to_string())).unwrap();
    let s = Statement::parse(short.as_bytes()).unwrap();
    assert!(s.proved.is_empty() && s.author.is_none());
}

#[test]
fn a_statement_with_a_fault_is_refused_with_its_field_and_line() {
    for (from, to, says) in [
        ("schema = 1", "schema = 2", "line 1: schema: must be 1, not 2"),
        (DIGEST, "47a7", "line 2: archive"),
        ("summary = \"It ends.\"\n", "", "summary: is required"),
        ("[\"Its time.\"]", "[]", "line 4: not-proved: has 0 items"),
        ("[\"Its time.\"]", "[1]", "line 4: not-proved: must hold strings"),
        ("[\"Its time.\"]", "[\"a\\nb\"]", "line 4: not-proved: has a control character"),
        ("says = ", "tells = ", "line 8: proved[0].tells: is not a known field"),
        ("2027-01-31", "2027-02-31", "line 11: author.agreed: must be a day"),
        ("https://", "http://", "line 12: author.link"),
    ] {
        let text = whole().replace(from, to);
        assert_ne!(text, whole());
        let e = Statement::parse(text.as_bytes()).unwrap_err().to_string();
        assert!(e.contains(says), "{from} as {to}: {e}");
    }
}
