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
