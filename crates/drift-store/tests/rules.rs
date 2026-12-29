use drift_core::{FileKind, RuleDraft, RuleMatchers};
use drift_store::{Store, StoreError};
use tempfile::tempdir;

fn open_store() -> (tempfile::TempDir, Store) {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("drift.db")).unwrap();
    (dir, store)
}

fn draft(name: &str, ext: &str, destination: &str) -> RuleDraft {
    RuleDraft {
        name: name.to_owned(),
        enabled: true,
        destination: destination.to_owned(),
        filename: None,
        matchers: RuleMatchers {
            ext: vec![ext.to_owned()],
            ..RuleMatchers::default()
        },
    }
}

#[test]
fn rules_round_trip_all_fields_and_validate_names() {
    let (_dir, mut store) = open_store();
    let full = RuleDraft {
        name: "Invoices".to_owned(),
        enabled: true,
        destination: "{{home}}/Documents/Finance/{{year}}".to_owned(),
        filename: Some("{{stem}} - {{rule}}.{{ext}}".to_owned()),
        matchers: RuleMatchers {
            ext: vec!["pdf".to_owned(), "docx".to_owned()],
            kind: vec![FileKind::Document],
            name_contains: Some("invoice".to_owned()),
            name_regex: Some("(?i)invoice|receipt".to_owned()),
            name_glob: Some("*receipt*".to_owned()),
            size_min: Some(1024),
            size_max: Some(10 * 1024 * 1024),
        },
    };
    let inserted = store.insert_rule(&full, false, 1_000).unwrap();
    assert_eq!(inserted.id, 1);
    assert_eq!(inserted.matchers, full.matchers);
    assert_eq!(inserted.filename, full.filename);
    assert_eq!(
        store.rule_by_id(inserted.id).unwrap(),
        Some(inserted.clone())
    );
    assert_eq!(store.list_rules().unwrap(), vec![inserted]);

    let duplicate = store
        .insert_rule(&draft("invoices", "txt", "/tmp/x"), false, 2_000)
        .unwrap_err();
    assert!(matches!(duplicate, StoreError::RuleNameTaken { .. }));
}

#[test]
fn rules_insert_top_or_bottom_move_update_toggle_and_delete() {
    let (_dir, mut store) = open_store();
    let a = store
        .insert_rule(&draft("A", "txt", "/tmp/a"), false, 1_000)
        .unwrap();
    let b = store
        .insert_rule(&draft("B", "txt", "/tmp/b"), false, 2_000)
        .unwrap();
    // Learned rules are inserted at the top.
    let c = store
        .insert_rule(&draft("C", "txt", "/tmp/c"), true, 3_000)
        .unwrap();
    let names = |store: &Store| -> Vec<String> {
        store
            .list_rules()
            .unwrap()
            .into_iter()
            .map(|rule| rule.name)
            .collect()
    };
    assert_eq!(names(&store), ["C", "A", "B"]);

    // Move up/down swaps neighbors; edge moves are no-ops.
    store.move_rule(a.id, -1).unwrap();
    assert_eq!(names(&store), ["A", "C", "B"]);
    store.move_rule(a.id, -2).unwrap();
    assert_eq!(names(&store), ["A", "C", "B"]);
    store.move_rule(c.id, 1).unwrap();
    assert_eq!(names(&store), ["A", "B", "C"]);
    store.move_rule(c.id, 1).unwrap();
    assert_eq!(names(&store), ["A", "B", "C"]);
    assert!(store.move_rule(999_999, 1).unwrap().is_none());

    // Toggle enabled.
    store.set_rule_enabled(b.id, false, 4_000).unwrap();
    assert!(!store.rule_by_id(b.id).unwrap().unwrap().enabled);
    assert!(!store.set_rule_enabled(999_999, false, 4_000).unwrap());

    // Update preserves order and rejects colliding names.
    let mut updated = draft("A2", "txt", "/tmp/a2");
    updated.filename = Some("{{stem}}.renamed.{{ext}}".to_owned());
    let result = store.update_rule(a.id, &updated, 5_000).unwrap().unwrap();
    assert_eq!(result.name, "A2");
    assert_eq!(names(&store), ["A2", "B", "C"]);
    let collision = store
        .update_rule(c.id, &draft("a2", "txt", "/tmp/c"), 6_000)
        .unwrap_err();
    assert!(matches!(collision, StoreError::RuleNameTaken { .. }));
    assert!(
        store
            .update_rule(999_999, &updated, 6_000)
            .unwrap()
            .is_none()
    );

    // Delete.
    assert!(store.delete_rule(b.id).unwrap());
    assert_eq!(names(&store), ["A2", "C"]);
    assert!(!store.delete_rule(b.id).unwrap());
}

#[test]
fn meta_values_upsert() {
    let (_dir, mut store) = open_store();
    assert_eq!(store.meta_value("legacy_rules_imported").unwrap(), None);
    store.set_meta_value("legacy_rules_imported", "1").unwrap();
    assert_eq!(
        store
            .meta_value("legacy_rules_imported")
            .unwrap()
            .as_deref(),
        Some("1")
    );
    store
        .set_meta_value("legacy_rules_imported", "yes")
        .unwrap();
    assert_eq!(
        store
            .meta_value("legacy_rules_imported")
            .unwrap()
            .as_deref(),
        Some("yes")
    );
}
