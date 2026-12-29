use dexsql_android::{scan, Options};
use std::{path::PathBuf, process::Command, sync::Once};
fn input(name: &str) -> PathBuf {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        assert!(Command::new("bash")
            .arg("scripts/fixtures.sh")
            .status()
            .unwrap()
            .success())
    });
    PathBuf::from("target/fixtures").join(name)
}
const SINK: &str = "Lsample/Sink;->consume(I)Ljava/lang/String;";
const ENTRY: &str = "Lsample/Entry;->post(I)Ljava/lang/String;";
const OTHER: &str = "Lsample/Other;->post(I)Ljava/lang/String;";
fn query(q: &str) -> Vec<String> {
    scan(&[input("sample.apk")], &[q], Options::default())
        .unwrap()
        .remove(0)
}

#[test]
fn overlapping_strings_and_mutf8() {
    let text=["SELECT DISTINCT method FROM method_strings WHERE value = '预约成功🌟'",
 "select descriptor from methods where contains_string = 'book' AND uses_string = 'bookings confirmed'",
 "select method from method_strings where value = 'book'","select descriptor from methods where contains_string='booking'"];
    let result = scan(&[input("sample.apk")], &text, Options::default()).unwrap();
    assert_eq!(result, [vec![SINK], vec![SINK], vec![], vec![SINK]]);
}
#[test]
fn cross_dex_calls_and_splits() {
    let q="SELECT DISTINCT method FROM method_calls WHERE callee IN (SELECT method FROM method_strings WHERE value = 'bookings confirmed')";
    for paths in [
        vec![input("sample.apk")],
        vec![
            input("part2/classes.dex"),
            input("resources.apk"),
            input("part1/classes.dex"),
        ],
    ] {
        for threads in [1, 2, 4] {
            let result = scan(
                &paths,
                &[q],
                Options {
                    threads,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(result[0], [ENTRY, OTHER]);
        }
    }
}
#[test]
fn no_literal_structural_filter() {
    assert_eq!(query("SELECT descriptor FROM methods WHERE proto='(I)Ljava/lang/String;' AND public=true AND static=false AND delegates=true AND extends='Lsample/Page;'"),[ENTRY]);
    assert_eq!(
        query("SELECT descriptor FROM methods WHERE name='post'"),
        [ENTRY, OTHER]
    );
}
#[test]
fn class_field_and_instruction_matching() {
    assert_eq!(
        query("select descriptor from classes where extends='Lsample/Screen;'"),
        ["Lsample/Entry;"]
    );
    assert_eq!(
        query("select descriptor from fields where field_type='I'"),
        ["Lsample/Entry;->clicks:I"]
    );
    assert_eq!(
        query("select descriptor from methods where writes='Lsample/Entry;->clicks:I'"),
        [ENTRY]
    );
    assert_eq!(query("select descriptor from methods where reads='Lsample/Entry;->clicks:I' and param_count=0"),["Lsample/Entry;->count()I"]);
    assert_eq!(
        query("select descriptor from methods where number=42017"),
        [SINK]
    );
    assert_eq!(
        query("select descriptor from methods where name='post' and opcodes='71 0c'"),
        [ENTRY, OTHER]
    );
}
#[test]
fn reject_incomplete_results() {
    let opt = Options {
        max_hits: 1,
        ..Default::default()
    };
    assert!(scan(
        &[input("sample.apk")],
        &["select descriptor from methods where name='post'"],
        opt
    )
    .unwrap_err()
    .contains("hit"));
    let opt = Options {
        max_dex_bytes: 16,
        ..Default::default()
    };
    assert!(scan(
        &[input("sample.apk")],
        &["select descriptor from methods"],
        opt
    )
    .unwrap_err()
    .contains("budget"));
}
#[test]
fn invalid_sql_or_inputs_fail_closed() {
    for q in [
        "DELETE FROM methods",
        "SELECT descriptor FROM methods WHERE nope=0",
        "SELECT method FROM method_calls WHERE value='x'",
        "SELECT descriptor FROM methods LIMIT 1",
        "SELECT descriptor FROM methods; DROP TABLE methods",
        "select descriptor from classes where static=true AND",
    ] {
        assert!(
            scan(&[input("sample.apk")], &[q], Options::default()).is_err(),
            "{q}"
        );
    }
    for path in [input("resources.apk"), PathBuf::from("Cargo.toml")] {
        assert!(scan(
            &[path],
            &["select descriptor from methods"],
            Options::default()
        )
        .is_err());
    }
}

#[test]
fn grouped_references_respect_and_direction_and_dex_local_ids() {
    let mut queries = (0..1000)
        .map(|i| {
            format!("select descriptor from methods where calls='Lsample/Sink;->missing{i}()V'")
        })
        .collect::<Vec<_>>();
    queries.extend([
        format!("select descriptor from methods where calls='{SINK}' and reads='Lsample/Entry;->clicks:I' and writes='Lsample/Entry;->clicks:I'"),
        format!("select descriptor from methods where calls='{SINK}' and calls='Lsample/Sink;->missing()V'"),
        "select descriptor from methods where writes='Lsample/Entry;->clicks:I' and param_descriptors='()'".into(),
        "select descriptor from methods where number=42017 and number=42017".into(),
        "select descriptor from methods where calls in (select descriptor from methods where name='consume') and name='post'".into(),
        "select descriptor from methods where calls in (select descriptor from methods where name='missing')".into(),
    ]);
    let sql = queries.iter().map(String::as_str).collect::<Vec<_>>();
    let rows = scan(&[input("sample.apk")], &sql, Options::default()).unwrap();
    assert!(rows[..1000].iter().all(Vec::is_empty));
    assert_eq!(
        rows[1000..],
        [
            vec![ENTRY],
            vec![],
            vec![],
            vec![SINK],
            vec![ENTRY, OTHER],
            vec![]
        ]
    );
}

#[test]
fn descriptors_partial_prototypes_and_overlapping_predicates() {
    let queries = [
        "select descriptor from methods where descriptor='Lsample/Entry;->count()I'",
        "select descriptor from methods where param_descriptors='(I)' and static=true",
        "select descriptor from methods where return_descriptor='Ljava/lang/String;' and public=true",
        "select descriptor from methods where contains_string='o' and contains_string='oo' and contains_string='book'",
        "select descriptor from methods where param_descriptors='()' and return_descriptor='I'",
        "select descriptor from methods where calls in (select descriptor from methods where number=42017) and extends='Lsample/Page;'",
    ];
    let result = scan(&[input("sample.apk")], &queries, Options::default()).unwrap();
    let count = "Lsample/Entry;->count()I";
    assert_eq!(
        result,
        [
            vec![count],
            vec![SINK],
            vec![ENTRY, OTHER, SINK],
            vec![SINK],
            vec![count],
            vec![ENTRY]
        ]
    );
}

#[test]
fn duplicate_declarations_and_inherited_ambiguity_fail() {
    let apk = input("sample.apk");
    for q in [
        "select descriptor from methods where name='post'",
        "select descriptor from classes where extends='Lsample/Page;' and descriptor='Lsample/Missing;'",
    ]{
        assert!(scan(&[apk.clone(), apk.clone()],&[q],Options::default()).unwrap_err().contains("duplicate"));
    }
}

fn select(sql: &str, params: &[&str]) -> dexsql_android::SqlResult {
    dexsql_android::select(&[input("sample.apk")], sql, params, Options::default()).unwrap()
}

#[test]
fn sql_joins_strings_calls_and_declarations_across_dex() {
    let out = select(
        "WITH targets AS (
        SELECT method FROM method_strings WHERE value = ?
    )
    SELECT m.name, c.method AS caller, c.callee, COUNT(*) AS occurrences
    FROM targets t JOIN method_calls c ON c.callee=t.method
    JOIN methods m ON m.descriptor=c.method
    GROUP BY c.method, c.callee ORDER BY caller",
        &["预约成功🌟"],
    );
    assert_eq!(out.columns, ["name", "caller", "callee", "occurrences"]);
    for (i, caller) in [ENTRY, OTHER].iter().enumerate() {
        assert_eq!(
            out.rows[i],
            ["post", caller, SINK, "1"].map(|s| Some(s.to_string()))
        );
    }
    assert_eq!(out.rows.len(), 2);
    assert!(select(
        "SELECT method FROM method_strings WHERE value=?",
        &["' OR 1=1 --"]
    )
    .rows
    .is_empty());
    assert_eq!(
        select(
            "SELECT method FROM method_strings WHERE value='BOOKINGS CONFIRMED' COLLATE NOCASE",
            &[]
        )
        .rows[0][0]
            .as_deref(),
        Some(SINK)
    );
}

#[test]
fn sql_exposes_instruction_occurrences_even_for_external_methods() {
    let out = select(
        "SELECT callee, callee_class, callee_name, callee_proto FROM method_calls
                   WHERE method=? AND callee_name=? ORDER BY offset",
        &[ENTRY, "consume"],
    );
    assert_eq!(
        out.rows[0],
        [SINK, "Lsample/Sink;", "consume", "(I)Ljava/lang/String;"].map(|s| Some(s.to_string()))
    );
    let external=select("SELECT callee FROM method_calls WHERE callee_class='Ljava/lang/Object;' AND callee_name='<init>'", &[]);
    assert!(!external.rows.is_empty());
    let fields = select(
        "SELECT field, access, field_type FROM method_fields WHERE method=? ORDER BY offset",
        &[ENTRY],
    );
    assert_eq!(
        fields.rows,
        ["read", "write"].map(|s| ["Lsample/Entry;->clicks:I", s, "I"].map(|t| Some(t.to_owned())))
    );
    assert_eq!(
        select(
            "SELECT DISTINCT method FROM method_fields WHERE field=? AND access='write'",
            &["Lsample/Entry;->clicks:I"]
        )
        .rows,
        [[Some(ENTRY.into())]]
    );
    assert_eq!(
        select("SELECT method FROM method_numbers WHERE value=42017", &[]).rows,
        [[Some(SINK.into())]]
    );
    assert_eq!(
        select(
            "SELECT value FROM method_strings WHERE method=? AND value LIKE 'book%'",
            &[SINK]
        )
        .rows,
        [[Some("bookings confirmed".into())]]
    );
}

#[test]
fn sql_hierarchy_parameters_and_multi_file_queries() {
    let paths = [
        input("part2/classes.dex"),
        input("resources.apk"),
        input("part1/classes.dex"),
    ];
    let out = dexsql_android::select(
        &paths,
        "WITH RECURSIVE chain(d) AS (
        SELECT superclass FROM classes WHERE descriptor=?
        UNION SELECT superclass FROM classes JOIN chain ON descriptor=d
    ) SELECT d FROM chain ORDER BY d",
        &["Lsample/Entry;"],
        Options::default(),
    )
    .unwrap();
    assert_eq!(
        out.rows,
        ["Ljava/lang/Object;", "Lsample/Page;", "Lsample/Screen;"].map(|s| [Some(s.to_string())])
    );
    let out = select(
        "SELECT p.type, m.return_descriptor, m.param_count, NULL AS missing
        FROM method_parameters p JOIN methods m ON m.descriptor=p.method
        WHERE p.method=? AND p.param_index=0",
        &[ENTRY],
    );
    assert_eq!(
        out.rows,
        [[
            Some("I".into()),
            Some("Ljava/lang/String;".into()),
            Some("1".into()),
            None
        ]]
    );
    assert_eq!(
        select(
            "SELECT interface FROM class_interfaces WHERE class_descriptor='Lsample/Page;'",
            &[]
        )
        .rows,
        [[Some("Ljava/io/Serializable;".into())]]
    );
    assert_eq!(select("SELECT name FROM fields WHERE class_descriptor='Lsample/Entry;' AND static=0 AND field_type='I'",&[]).rows,[[Some("clicks".into())]]);
}

#[test]
fn sql_is_read_only_and_fails_on_limits_or_bad_bindings() {
    for sql in [
        "DELETE FROM methods",
        "CREATE TABLE x(a)",
        "PRAGMA user_version",
        "ATTACH ':memory:' AS x",
        "SELECT 1; SELECT 2",
        "SELECT ?",
        "SELECT * FROM missing_table",
    ] {
        assert!(
            dexsql_android::select(&[input("sample.apk")], sql, &[], Options::default()).is_err(),
            "{sql}"
        );
    }
    let options = Options {
        max_hits: 1,
        ..Options::default()
    };
    assert!(dexsql_android::select(
        &[input("sample.apk")],
        "SELECT * FROM methods",
        &[],
        options
    )
    .is_err());
    assert_eq!(
        select(
            "SELECT COUNT(*) FROM methods WHERE name='post' OR name='consume'",
            &[]
        )
        .rows,
        [[Some("3".into())]]
    );
}

#[test]
fn sql_batches_string_rules_without_restarting_the_cursor_per_value() {
    let q =
        "SELECT method, value FROM method_strings WHERE value IN (?, ?, NULL, ?) ORDER BY value";
    let params = ["预约成功🌟", "bookings confirmed", "bookings confirmed"];
    let rows = select(q, &params).rows;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row[0].as_deref() == Some(SINK)));
    let plan = select(&format!("EXPLAIN QUERY PLAN {q}"), &params);
    assert!(
        plan.rows
            .iter()
            .any(|r| r[3].as_ref().unwrap().contains("VIRTUAL TABLE INDEX 20")),
        "{plan:?}"
    );
    assert_eq!(
        select(
            "SELECT count(*) FROM method_calls WHERE callee IN
        (SELECT method FROM method_strings WHERE value IN ('bookings confirmed', 'missing'))",
            &[]
        )
        .rows,
        [[Some("2".into())]]
    );
}

#[test]
fn sql_java_literals_with_isolated_surrogates_are_searchable() {
    let want = "odd\u{fffd}x🌟\u{fffd}";
    for q in [
        "SELECT value FROM method_strings WHERE value LIKE 'odd%' AND length(?) > 0",
        "SELECT value FROM method_strings WHERE value = ?",
        "SELECT value FROM method_strings WHERE value IN (?, 'absent', NULL)",
    ] {
        assert_eq!(select(q, &[want]).rows, [[Some(want.into())]]);
    }
}

#[test]
fn sql_find_adjacent_instructions_without_string_constants() {
    let rows = select(
        "WITH ops AS (
           SELECT method, opcode, lead(opcode) OVER (ORDER BY offset) AS next
           FROM method_opcodes WHERE method = ?
         )
         SELECT method FROM ops WHERE opcode = 0x71 AND next = 0x0c",
        &[ENTRY],
    );
    assert_eq!(rows.rows, [[Some(ENTRY.to_string())]]);
}
