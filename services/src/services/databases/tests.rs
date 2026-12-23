use super::*;
use crate::datatypes::{CurrentProject, SharedAppData};
use std::sync::Arc;

#[test]
fn a_block_reads_its_settings_then_its_query() {
    let block = read_block("@connection Orders\n@rows 5\n@timeout 2\n\nSELECT 1\nFROM x").unwrap();
    assert_eq!(block, Block { connection: String::from("Orders"), rows: 5, timeout: Duration::from_secs(2), sql: String::from("SELECT 1\nFROM x") });
    assert_eq!(read_block("SELECT 1").unwrap().rows, ROWS);
    assert_eq!(read_block("@rows 999999999\nSELECT 1").unwrap().rows, MOST_ROWS, "kept to the most");
    assert!(read_block("@colour red\nSELECT 1").unwrap_err().contains("isn't a query setting"));
    assert!(read_block("@connection x\n").unwrap_err().contains("no query"));
    // (An @ in the query itself is SQL Server's, not a setting)
    assert_eq!(read_block("SELECT 1\n@x").unwrap().sql, "SELECT 1\n@x");
}

#[test]
fn what_changes_data_is_told_from_what_reads_warily() {
    for reads in ["SELECT * FROM t", "  with a as (select 1) select * from a", "SELECT 'DELETE FROM t' AS s", "-- DROP TABLE t\nSELECT 1", "EXPLAIN SELECT 1", "SHOW TABLES", "PRAGMA table_info(t)", "SELECT 1; SELECT 2;"] {
        assert!(!changes_data(reads), "{reads}");
    }
    for changes in ["DELETE FROM t", "UPDATE t SET a = 1", "SELECT * INTO copy FROM t", "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x", "SELECT 1; DROP TABLE t", "EXEC sp_who", "PRAGMA journal_mode = WAL", "VACUUM", "", "-- only a comment"] {
        assert!(changes_data(changes), "{changes}");
    }
}

/// PostgreSQL's dollar quotes and E'' strings are read as it reads them, so a statement can't hide after a quote it
/// doesn't see; ending the read's transaction is a change.
#[test]
fn postgres_quotes_cant_hide_a_change() {
    for hidden in ["SELECT $$'$$; COMMIT; DELETE FROM t; -- '", "SELECT $q$'$q$; DELETE FROM t; -- '", "SELECT E'x\\''; DELETE FROM t; -- '", "SELECT 'x\\'; DELETE FROM t; -- '", "SELECT 1 /* /* */ ' */ ; DELETE FROM t; -- '", "SELECT 1; COMMIT", "SELECT 'open"] {
        assert!(changes_data_in(hidden, "postgres"), "{hidden}");
        assert!(changes_data(hidden), "{hidden}");
    }
    for reads in ["SELECT $$it's; DELETE$$ AS s", "SELECT $1::int, a$b FROM t", "SELECT E'it\\'s; DELETE' AS s", "SELECT CASE WHEN a THEN 1 END AS start FROM t"] {
        assert!(!changes_data_in(reads, "postgres"), "{reads}");
    }
}

/// MySQL's backslash escapes, # comments and run comments are read as it reads them.
#[test]
fn mysql_quotes_and_comments_cant_hide_a_change() {
    for hidden in ["SELECT 'x\\'' ; COMMIT; DELETE FROM t; -- '", "SELECT \"x\\\"\"; DELETE FROM t; # \"", "SELECT 1 # '\n; DELETE FROM t", "SELECT 1--1; DELETE FROM t", "SELECT 1 /*! ; DELETE FROM t */", "SELECT 1 /*M! ; COMMIT; DELETE FROM t */"] {
        assert!(changes_data_in(hidden, "mysql"), "{hidden}");
        assert!(changes_data(hidden), "{hidden}");
    }
    for reads in ["SELECT 'it''s' AS s # a note; DELETE", "SELECT 1 -- a note; DELETE"] {
        assert!(!changes_data_in(reads, "mysql"), "{reads}");
    }
}

/// SQL Server's bracketed names are read as it reads them.
#[test]
fn sql_server_brackets_cant_hide_a_change() {
    for hidden in ["SELECT 1 AS ['] ; COMMIT TRANSACTION; DELETE FROM t --']", "SELECT 1 AS [a]]'] COMMIT TRANSACTION --']", "SELECT 1 /* /* */ ' */ COMMIT TRANSACTION -- '"] {
        assert!(changes_data_in(hidden, "sqlserver"), "{hidden}");
        assert!(changes_data(hidden), "{hidden}");
    }
    assert!(!changes_data_in("SELECT [it's] FROM [t]", "sqlserver"));
}

/// SQLite and SurrealDB: a quote left open, or ending the transaction, is a change; SurrealDB's backslash escapes
/// are read both ways.
#[test]
fn sqlite_and_surrealdb_quotes_cant_hide_a_change() {
    for hidden in ["SELECT 'open", "SELECT 1; COMMIT", "SELECT 1 /* open"] {
        assert!(changes_data_in(hidden, "sqlite"), "{hidden}");
    }
    assert!(changes_data_in("SELECT * FROM t WHERE a = 'x\\''; DELETE t; -- '", "surrealdb"));
    assert!(!changes_data_in("SELECT * FROM t WHERE a = 'it''s'", "sqlite"));
}

/// SurrealDB's `#` and `//` comments and `⟨...⟩` names, and SQLite's `[...]` names, are read as they read them, so a
/// quote inside one can't hide what follows it.
#[test]
fn surrealdb_comments_and_names_and_sqlite_brackets_cant_hide_a_change() {
    for hidden in ["SELECT * FROM t # '\n; DELETE t; -- '", "SELECT * FROM t // '\n; DELETE t; -- '", "SELECT * FROM ⟨'⟩; DELETE t; --'"] {
        assert!(changes_data_in(hidden, "surrealdb"), "{hidden}");
        assert!(changes_data(hidden), "{hidden}");
    }
    assert!(!changes_data_in("SELECT * FROM ⟨it's⟩ # a note; DELETE\n// another; DELETE", "surrealdb"));
    assert!(changes_data_in("SELECT 1 AS ['] ; COMMIT; DELETE FROM t --']", "sqlite"));
    assert!(!changes_data_in("SELECT [it's] FROM [t]", "sqlite"));
}

/// A page judges a block by the kind of the connection it names, as `db_query` finds it; none named, the only one.
#[test]
fn a_blocks_connection_kind_is_found_as_a_query_finds_it() {
    let databases: Databases = serde_json::from_value(serde_json::json!({ "connections": [{ "id": "files", "name": "Files", "kind": "sqlserver", "environments": {} }] })).unwrap();
    assert_eq!(kind_for(&databases, "FILES").as_deref(), Some("sqlserver"));
    assert_eq!(kind_for(&databases, "").as_deref(), Some("sqlserver"), "the only one");
    assert_eq!(kind_for(&databases, "other"), None);
}

#[test]
fn names_become_each_databases_parameters_outside_quotes_only() {
    let sql = "SELECT * FROM t WHERE a = {ID} AND b = '{ID}' AND c = {NAME} AND d = {ID} -- {X}";
    assert_eq!(with_parameters(sql, "postgres"), (String::from("SELECT * FROM t WHERE a = $1 AND b = '{ID}' AND c = $2 AND d = $1 -- {X}"), vec![String::from("ID"), String::from("NAME")]));
    assert_eq!(with_parameters(sql, "sqlserver").0, "SELECT * FROM t WHERE a = @P1 AND b = '{ID}' AND c = @P2 AND d = @P1 -- {X}");
    assert_eq!(with_parameters(sql, "sqlite").0, "SELECT * FROM t WHERE a = ?1 AND b = '{ID}' AND c = ?2 AND d = ?1 -- {X}");
    assert_eq!(with_parameters(sql, "surrealdb").0, "SELECT * FROM t WHERE a = $p1 AND b = '{ID}' AND c = $p2 AND d = $p1 -- {X}");
    // (MySQL's ? is one for each use)
    assert_eq!(with_parameters(sql, "mysql"), (String::from("SELECT * FROM t WHERE a = ? AND b = '{ID}' AND c = ? AND d = ? -- {X}"), vec![String::from("ID"), String::from("NAME"), String::from("ID")]));
    // (Braces that aren't a name stay)
    assert_eq!(with_parameters("SELECT '{', {1}, { }", "postgres").0, "SELECT '{', {1}, { }");
}

#[test]
fn connections_are_checked_before_theyre_saved() {
    let place = |host: &str| std::collections::BTreeMap::from([(String::from("*"), Place { host: host.to_string(), password: String::from("DB_PASSWORD"), ..Place::default() })]);
    let good = Databases { connections: vec![Connection { id: String::from("orders"), name: String::from("Orders"), kind: String::from("postgres"), environments: place("db.example.com") }] };
    assert!(check(&good).is_ok());
    let mut twice = good.clone();
    twice.connections.push(good.connections[0].clone());
    assert!(check(&twice).unwrap_err().contains("id of its own"));
    let mut no_kind = good.clone();
    no_kind.connections[0].kind = String::from("oracle");
    assert!(check(&no_kind).unwrap_err().contains("which kind"));
    let mut no_host = good.clone();
    no_host.connections[0].environments = place("-oProxyCommand=x");
    assert!(check(&no_host).unwrap_err().contains("needs a server"));
    let mut outside = good.clone();
    outside.connections[0].kind = String::from("sqlite");
    outside.connections[0].environments = std::collections::BTreeMap::from([(String::from("*"), Place { file: String::from("../elsewhere.db"), ..Place::default() })]);
    assert!(check(&outside).unwrap_err().contains("in the project's folder"));
    let mut typed_password = good;
    typed_password.connections[0].environments.get_mut("*").unwrap().password = String::from("hunter 2!");
    assert!(check(&typed_password).unwrap_err().contains("variable's name"));
}

/// Connections are never saved through a `.taskproxy` that's a link out of the project.
#[cfg(unix)]
#[test]
fn connections_are_never_saved_through_a_link_out_of_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    let root = std::path::PathBuf::from(root);
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::remove_dir_all(root.join(".taskproxy")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(".taskproxy")).unwrap();
    let databases = Databases { connections: vec![Connection { id: String::from("shop"), name: String::from("Shop"), kind: String::from("sqlite"), environments: std::collections::BTreeMap::from([(String::from("*"), Place { file: String::from("shop.db"), ..Place::default() })]) }] };
    assert!(databases_save(&app, databases, &crate::services::whole_files::Base::unchecked()).unwrap_err().contains("outside the project"));
    assert!(!outside.join("databases.json").exists());
}

/// A project with a SQLite database and a connection to it, its environments `dev` and `prod` (protected).
fn sqlite_project(dir: &std::path::Path) -> (AppCtx, String) {
    let (app, _) = crate::app::tests::test_app(dir);
    let root = dir.join("repo");
    std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
    let db = rusqlite::Connection::open(root.join("shop.db")).unwrap();
    db.execute_batch("CREATE TABLE orders (id INTEGER, customer TEXT, total REAL); INSERT INTO orders VALUES (1, 'sam', 9.5), (2, 'ana', 12), (3, 'sam', 3.25);").unwrap();
    drop(db);
    let databases = json!({ "connections": [{ "id": "shop", "name": "Shop", "kind": "sqlite", "environments": { "*": { "file": "shop.db" } } }] });
    std::fs::write(root.join(DATABASES_FILE), databases.to_string()).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut project = app.state::<CurrentProject>().lock().unwrap();
        project.id = String::from("p1");
        project.path = path.clone();
        project.data.insert(String::from("_environments"), json!([{ "name": "dev" }, { "name": "prod", "protected": true }]));
        project.data.insert(String::from("_activeEnvironment"), json!("dev"));
    }
    (app, path)
}

/// A trusted project's query runs on its SQLite database with the page's values as parameters, keeps only the rows
/// asked for, and is kept in what ran from the page; an untrusted project's doesn't run.
#[tokio::test]
async fn a_query_runs_with_its_values_as_parameters_and_is_kept_with_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    let query = String::from("@rows 1\nSELECT id, customer, total FROM orders WHERE customer = {CUSTOMER} ORDER BY id");
    let values = Some(json!({ "CUSTOMER": "sam" }).as_object().unwrap().clone());
    let refused = db_query(&app, query.clone(), Some(String::from("page1")), values.clone(), false, false, false).await.unwrap_err();
    assert!(refused.contains("not trusted"), "{refused}");
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root]));
    let answer = db_query(&app, query, Some(String::from("page1")), values, false, false, false).await.unwrap();
    assert_eq!(answer["sets"][0]["columns"], json!(["id", "customer", "total"]));
    assert_eq!(answer["sets"][0]["rows"], json!([[1, "sam", 9.5]]));
    assert_eq!(answer["sets"][0]["truncated"], true, "the second of sam's left out");
    assert_eq!(answer["environment"], "dev");
    assert_eq!(answer["changes"], false);
    let log = db_query_log(&app, String::from("page1")).unwrap();
    assert_eq!(log[0]["connection"], "Shop");
    assert_eq!(log[0]["rows"], 1);
    // A value that's SQL is only a value
    let sneaky = Some(json!({ "CUSTOMER": "x' OR '1'='1" }).as_object().unwrap().clone());
    let none = db_query(&app, String::from("SELECT * FROM orders WHERE customer = {CUSTOMER}"), None, sneaky, false, false, false).await.unwrap();
    assert_eq!(none["sets"][0]["rows"], json!([]));
    let missing = db_query(&app, String::from("SELECT * FROM orders WHERE id = {ORDER_ID}"), None, None, false, false, false).await.unwrap_err();
    assert!(missing.contains("{ORDER_ID} has no value"), "{missing}");
}

/// A block's variable takes what's typed in its field; with nothing typed, the page's variable of its name, else the
/// project's, else the global one, passing over one set empty; else its example; else it has no value.
#[tokio::test]
async fn a_blocks_variables_take_whats_typed_else_the_page_project_then_global_variable() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root]));
    let query = String::from("SELECT id FROM orders WHERE customer = {who = 'sam'} AND total > {least = 0} ORDER BY id");
    let run = |fields: Value, page: Value| db_query_with(&app, query.clone(), None, page.as_object().cloned(), fields.as_object().cloned(), false, false, false);
    let rows = |answer: Result<Value, String>| answer.unwrap()["sets"][0]["rows"].clone();
    // (Nothing set anywhere: the examples)
    assert_eq!(rows(run(json!({}), json!({})).await), json!([[1], [3]]));
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("who"), json!("ana"));
    assert_eq!(rows(run(json!({}), json!({})).await), json!([[2]]), "the global variable");
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("who"), json!(""));
    assert_eq!(rows(run(json!({}), json!({})).await), json!([[2]]), "the project's, set empty, passed over");
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("who"), json!("sam"));
    assert_eq!(rows(run(json!({}), json!({})).await), json!([[1], [3]]), "the project's before the global one");
    assert_eq!(rows(run(json!({}), json!({ "who": "ana" })).await), json!([[2]]), "the page's before the project's");
    // (Typed: before them all, and empty typed is nothing typed)
    assert_eq!(rows(run(json!({ "WHO": "sam", "least": "5" }), json!({ "who": "ana" })).await), json!([[1]]));
    assert_eq!(rows(run(json!({ "who": "" }), json!({ "who": "ana" })).await), json!([[2]]));
    // (No example and no value anywhere)
    let missing = db_query_with(&app, String::from("SELECT id FROM orders WHERE id = {nobody}"), None, None, None, false, false, false).await.unwrap_err();
    assert!(missing.contains("{nobody} has no value"), "{missing}");
}

/// A variable's value says where it came from, with the variable's name as it's written there, and a secret stays
/// secret: the project's secret variables and every global one.
#[test]
fn a_derived_value_says_where_it_came_from() {
    let variable = |name: &str, example: Option<&str>, declared: bool| SqlVariable { name: name.into(), example: example.map(String::from), help: String::new(), declared };
    let page = json!({ "Search": "pg" }).as_object().unwrap().clone();
    let project: std::collections::HashMap<String, Value> = [("token".to_string(), json!("t0ken_value")), ("email".to_string(), json!("a@b.c"))].into();
    let global: std::collections::HashMap<String, Value> = [("region".to_string(), json!("west"))].into();
    let definitions = vec![String::from("token|secret|")];
    let derive = |input: &str, v: &SqlVariable| derived_value(input, v, &page, &project, &definitions, &global);
    let d = derive("", &variable("search", Some("x"), false)).unwrap();
    assert_eq!((d.text.as_str(), d.from, d.secret), ("pg", Source::Page(String::from("Search")), false));
    let d = derive("", &variable("token", None, false)).unwrap();
    assert_eq!((d.from, d.secret), (Source::Project(String::from("token")), true));
    let d = derive("", &variable("region", None, false)).unwrap();
    assert_eq!((d.from, d.secret), (Source::Global(String::from("region")), true));
    assert_eq!(derive("typed", &variable("region", None, false)).unwrap().from, Source::Input);
    assert_eq!(derive("", &variable("missing", Some("ex"), false)).unwrap().from, Source::Example);
    assert_eq!(derive("", &variable("missing", None, false)), None);
    assert_eq!(derive("", &variable("v_email", Some("x"), true)).unwrap().from, Source::Project(String::from("email")), "a DECLARE line's v_ left out");
}

/// What ran is kept with the project it ran in: once another project is open, that one's log isn't given it.
#[test]
fn what_ran_is_kept_only_with_the_project_it_ran_in() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    keep_in_log(&app, &root, "page1", json!({ "query": "SELECT 1" }));
    assert_eq!(db_query_log(&app, String::from("page1")).unwrap().as_array().map(Vec::len), Some(1));
    {
        let mut project = app.state::<CurrentProject>().lock().unwrap();
        project.id = String::from("p2");
        project.path = dir.path().join("other").to_string_lossy().to_string();
        project.data.clear();
    }
    keep_in_log(&app, &root, "page1", json!({ "query": "SELECT 2" }));
    assert_eq!(db_query_log(&app, String::from("page1")).unwrap(), json!([]));
}

/// A secret in a failed query's error is masked in what ran from the page, and for a browser in the error too.
#[tokio::test]
async fn a_secret_in_an_error_is_masked_where_its_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root]));
    {
        let mut project = app.state::<CurrentProject>().lock().unwrap();
        project.data.insert(String::from("tableToken"), json!("hidden_table_s3cret"));
        project.variables = vec![String::from("tableToken|secret|")];
    }
    let query = String::from("SELECT * FROM hidden_table_s3cret");
    let failed = db_query(&app, query.clone(), Some(String::from("page1")), None, false, false, false).await.unwrap_err();
    assert!(failed.contains("hidden_table_s3cret"), "this computer sees its own error: {failed}");
    let log = db_query_log(&app, String::from("page1")).unwrap();
    let error = log[0]["error"].as_str().unwrap();
    assert!(error.contains("no such table") && !error.contains("s3cret"), "{error}");
    let browser = db_query(&app, query, None, None, false, false, true).await.unwrap_err();
    assert!(!browser.contains("s3cret"), "{browser}");
}

/// A browser's answer masks a secret written with escapes in JSON, and one found across an escape, value by value,
/// never turning the answer into nothing.
#[tokio::test]
async fn a_browsers_answer_masks_secrets_with_quotes_and_across_escapes() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root]));
    {
        let mut project = app.state::<CurrentProject>().lock().unwrap();
        project.data.insert(String::from("quoted"), json!("say \"s3cret\" now"));
        project.data.insert(String::from("plain"), json!("nb2c3d4e5"));
        project.variables = vec![String::from("quoted|secret|"), String::from("plain|secret|")];
    }
    let query = String::from("SELECT 'say \"s3cret\" now' AS a, 'a' || char(10) || 'b2c3d4e5' AS b");
    let answer = db_query(&app, query, None, None, false, false, true).await.unwrap();
    assert_eq!(answer["sets"][0]["rows"], json!([["***", "a\nb2c3d4e5"]]));
    assert_eq!(answer["environment"], "dev");
}

/// A query that changes data runs only when asked to, and in a protected environment only once confirmed too.
#[tokio::test]
async fn a_change_runs_only_when_asked_and_in_a_protected_environment_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root]));
    let delete = String::from("DELETE FROM orders WHERE id = 1");
    let asked = db_query(&app, delete.clone(), None, None, false, false, false).await.unwrap_err();
    assert!(asked.starts_with(CHANGES), "{asked}");
    let done = db_query(&app, delete, None, None, true, false, false).await.unwrap();
    assert_eq!(done["sets"][0]["affected"], 1);
    assert_eq!(done["changes"], true);
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("_activeEnvironment"), json!("prod"));
    let protected = db_query(&app, String::from("DELETE FROM orders WHERE id = 2"), None, None, true, false, false).await.unwrap_err();
    assert!(protected.starts_with(crate::services::page_scripts::PROTECTED), "{protected}");
    db_query(&app, String::from("DELETE FROM orders WHERE id = 2"), None, None, true, true, false).await.unwrap();
    // A read in prod asks nothing
    let left = db_query(&app, String::from("SELECT count(*) AS n FROM orders"), None, None, false, false, false).await.unwrap();
    assert_eq!(left["sets"][0]["rows"], json!([[1]]));
}

/// A read misjudged as one still changes nothing: SQLite opens read only for it (and every driver rolls a read back).
#[test]
fn a_read_can_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.db");
    rusqlite::Connection::open(&file).unwrap().execute_batch("CREATE TABLE t (a INTEGER); INSERT INTO t VALUES (1);").unwrap();
    let target = Target { kind: String::from("sqlite"), host: String::new(), port: 0, database: String::new(), user: String::new(), password: String::new(), file: file.clone(), namespace: String::new(), tls: String::new(), trust_cert: false, via: None };
    let ask = Ask { sql: String::from("DELETE FROM t"), params: Vec::new(), read_only: true, rows: 10, timeout: Duration::from_secs(60) };
    assert!(drivers::sqlite(&target, &ask, Duration::from_secs(60)).is_err());
    let count: i64 = rusqlite::Connection::open(&file).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 1);
    // Several statements give a result each
    let ask = Ask { sql: String::from("SELECT a FROM t; SELECT a + 1 AS b FROM t"), params: Vec::new(), read_only: true, rows: 10, timeout: Duration::from_secs(60) };
    let sets = drivers::sqlite(&target, &ask, Duration::from_secs(60)).unwrap();
    assert_eq!((sets.len(), sets[1].columns.clone(), sets[1].rows.clone()), (2, vec![String::from("b")], vec![vec![json!(2)]]));
}

/// SurrealDB is asked over its HTTP API with the values as its own parameters, its records read as a table.
#[tokio::test]
async fn surrealdb_is_asked_over_http_with_its_parameters() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root.clone()]));
    {
        let mut project = app.state::<CurrentProject>().lock().unwrap();
        project.data.insert(String::from("surrealPassword"), json!("s3cret-pass"));
        project.variables = vec![String::from("surrealPassword|secret|")];
    }
    let databases = json!({ "connections": [{ "id": "graph", "name": "Graph", "kind": "surrealdb", "environments": { "*": { "host": "graph.example.com", "namespace": "app", "database": "main", "user": "root", "password": "SURREAL_PASSWORD" } } }] });
    std::fs::write(std::path::Path::new(&root).join(DATABASES_FILE), databases.to_string()).unwrap();
    let played = crate::os::play(&app);
    let answer = json!([{ "status": "OK", "time": "1ms", "result": [{ "id": "person:1", "name": "Sam" }, { "id": "person:2", "age": 40 }] }]);
    played.reply("https://graph.example.com:8000/sql?p1=Sam", crate::os::HttpReply { status: 200, headers: Vec::new(), body: answer.to_string().into_bytes() });
    let values = Some(json!({ "NAME": "Sam" }).as_object().unwrap().clone());
    let result = db_query(&app, String::from("SELECT * FROM person WHERE name = {NAME}"), None, values, false, false, true).await.unwrap();
    assert_eq!(result["sets"][0]["columns"], json!(["id", "name", "age"]));
    assert_eq!(result["sets"][0]["rows"], json!([["person:1", "Sam", null], ["person:2", null, 40]]));
    let sent = played.sent();
    assert_eq!(sent[0].body, b"SELECT * FROM person WHERE name = $p1");
    assert!(sent[0].headers.contains(&(String::from("surreal-ns"), String::from("app"))));
    let auth = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "root:s3cret-pass");
    assert!(sent[0].headers.contains(&(String::from("Authorization"), format!("Basic {auth}"))));
    // An error from the database is said as it says it
    played.reply("https://graph.example.com:8000/sql", crate::os::HttpReply { status: 200, headers: Vec::new(), body: json!([{ "status": "ERR", "result": "There was a problem with the query" }]).to_string().into_bytes() });
    let failed = db_query(&app, String::from("SELECT * FROM nothing"), None, None, false, false, false).await.unwrap_err();
    assert_eq!(failed, "There was a problem with the query");
}

/// A database on the network is reached through the computer: the played computer has no network, so nothing leaves
/// a test, and what was asked for is seen.
#[tokio::test]
async fn a_network_database_is_reached_through_the_computer() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root.clone()]));
    let databases = json!({ "connections": [
        { "id": "pg", "name": "Orders", "kind": "postgres", "environments": { "dev": { "host": "dev-db.example.com", "database": "orders" }, "prod": { "host": "db.example.com", "port": 6543 } } },
        { "id": "ms", "name": "Legacy", "kind": "sqlserver", "environments": { "*": { "host": "sql.example.com" } } },
        { "id": "my", "name": "Shop", "kind": "mysql", "environments": { "*": { "host": "mysql.example.com" } } },
    ] });
    std::fs::write(std::path::Path::new(&root).join(DATABASES_FILE), databases.to_string()).unwrap();
    let played = crate::os::play(&app);
    for (connection, host) in [("Orders", "dev-db.example.com"), ("Legacy", "sql.example.com"), ("Shop", "mysql.example.com")] {
        let refused = db_query(&app, format!("@connection {connection}\nSELECT 1"), None, None, false, false, false).await.unwrap_err();
        assert!(refused.contains("no network") && refused.contains(host), "{refused}");
    }
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("_activeEnvironment"), json!("prod"));
    let _ = db_query(&app, String::from("@connection orders\nSELECT 1"), None, None, false, false, false).await;
    assert_eq!(played.connects(), vec![(String::from("dev-db.example.com"), 5432), (String::from("sql.example.com"), 1433), (String::from("mysql.example.com"), 3306), (String::from("db.example.com"), 6543)]);
    let password = json!({ "connections": [{ "id": "pg", "name": "Orders", "kind": "postgres", "environments": { "*": { "host": "db.example.com", "password": "ORDERS_PASSWORD" } } }] });
    std::fs::write(std::path::Path::new(&root).join(DATABASES_FILE), password.to_string()).unwrap();
    let unset = db_query(&app, String::from("SELECT 1"), None, None, false, false, false).await.unwrap_err();
    assert!(unset.contains("ORDERS_PASSWORD has no value"), "{unset}");
}

#[test]
fn tables_are_listed_with_their_columns_in_order() {
    let rows = vec![(String::from("a"), String::from("id"), String::from("int")), (String::from("a"), String::from("name"), String::from("text")), (String::from("b"), String::from("x"), String::from("real"))];
    assert_eq!(tables_of(rows), json!([{ "table": "a", "columns": [{ "name": "id", "type": "int" }, { "name": "name", "type": "text" }] }, { "table": "b", "columns": [{ "name": "x", "type": "real" }] }]));
}

#[test]
fn sqlite_files_are_found_in_the_project_ignored_or_not() {
    let dir = tempfile::tempdir().unwrap();
    for file in ["data/app.db", "local.sqlite3", "notes.txt", ".git/x.db", "node_modules/y.sqlite"] {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }
    std::fs::write(dir.path().join(".gitignore"), "*.db\n").unwrap();
    assert_eq!(sqlite_files(dir.path()), vec![String::from("data/app.db"), String::from("local.sqlite3")]);
}

/// PostgreSQL reads every character outside ASCII as part of a name, so a `$` or an `E` after one starts no quote,
/// and a dollar quote's tag may hold one: neither hides what follows.
#[test]
fn postgres_names_and_tags_outside_ascii_cant_hide_a_change() {
    for hidden in ["SELECT 1 AS \u{2192}$$ ; COMMIT; DELETE FROM t; SELECT 1 AS \u{2192}$$", "SELECT $\u{2192}$ ' $\u{2192}$ ; COMMIT; DELETE FROM t; --'", "SELECT \u{2192}E'\\'; COMMIT; DELETE FROM t; --'"] {
        assert!(changes_data_in(hidden, "postgres"), "{hidden}");
        assert!(changes_data(hidden), "{hidden}");
    }
    assert!(!changes_data_in("SELECT $\u{2192}$it's; DELETE$\u{2192}$ AS s, caf\u{e9}$x FROM t", "postgres"));
}

/// A line comment holding a line end that only some databases read as one can't be judged, so it asks first; MySQL's
/// `--` is a comment only before an ASCII space.
#[test]
fn a_line_end_only_some_databases_read_cant_hide_a_change() {
    for hidden in ["SELECT 1 -- \r; COMMIT; DELETE FROM t", "SELECT 1 -- \u{2028} ' \n ; COMMIT; DELETE FROM t -- '", "SELECT 1 # \u{85}; DELETE FROM t", "SELECT 1 // \u{c}; DELETE t"] {
        for (kind, _) in KINDS {
            assert!(changes_data_in(hidden, kind), "{kind}: {hidden:?}");
        }
    }
    assert!(changes_data_in("SELECT 1 --\u{a0}' \n ' ; COMMIT; DELETE FROM t; #  '", "mysql"));
    assert!(!changes_data("SELECT 1 -- a note\r\nFROM t"), "a Windows line end is every database's");
}

/// SurrealDB has no transaction to roll a read back in, so what a read could run is a change: its own functions,
/// scripts, web requests, a pattern whose quote would hide what follows, and a backslash in a backticked name.
#[test]
fn surrealdb_calls_patterns_and_backticks_cant_hide_a_change() {
    for hidden in [
        "SELECT * FROM fn::purge()",
        "SELECT fn :: purge() FROM t",
        "SELECT * FROM http::post('https://example.com', {})",
        "SELECT * FROM function() { return 1; }",
        "SELECT /'/ FROM t; DELETE t; SELECT /'/ FROM t",
        "SELECT `a\\` FROM t; ' ` ; DELETE t; # '",
        "SELECT * FROM (REBUILD INDEX i ON t)",
    ] {
        assert!(changes_data_in(hidden, "surrealdb"), "{hidden}");
        assert!(changes_data(hidden), "{hidden}");
    }
    for reads in ["SELECT total / 2 AS half FROM t", "SELECT `it's` FROM t", "SELECT 'fn::x', \"http::get\" FROM t", "SELECT my_function(a), string::len(b) FROM t"] {
        assert!(!changes_data_in(reads, "surrealdb"), "{reads}");
    }
    assert!(!changes_data_in("SELECT a / b / c FROM t", "postgres"), "division is only unsure where patterns are written so");
}

/// A SQLite query over its time limit stops itself and is rolled back, whatever it was doing: a change is never
/// committed after it's said to be stopped.
#[tokio::test]
async fn a_sqlite_change_over_its_limit_is_rolled_back() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = sqlite_project(dir.path());
    let file = std::path::Path::new(&root).join("shop.db");
    let target = Target { kind: String::from("sqlite"), host: String::new(), port: 0, database: String::new(), user: String::new(), password: String::new(), file: file.clone(), namespace: String::new(), tls: String::new(), trust_cert: false, via: None };
    // (The count never ends by itself: only the limit ends it, however fast the computer)
    let sql = String::from("DELETE FROM orders; WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c");
    let ask = Ask { sql, params: Vec::new(), read_only: false, rows: 10, timeout: Duration::from_millis(1) };
    let stopped = drivers::run(crate::os::of(&app), target, ask).await.unwrap_err();
    assert!(stopped.contains("was stopped"), "{stopped}");
    let count: i64 = rusqlite::Connection::open(&file).unwrap().query_row("SELECT count(*) FROM orders", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 3, "the delete before it was rolled back");
}

/// A PostgreSQL server on this computer's loopback that answers BEGIN, COMMIT and ROLLBACK, and to anything else (a
/// simple query, or one prepared and run with parameters) a text column `n` of `rows` rows that never ends, as the
/// rest of a table too large to send. With no rows, a simple query is done at once, but one naming `DeletePost` in a
/// read-only transaction is refused as PostgreSQL refuses a change there. It says what it was asked.
async fn endless_postgres(rows: usize) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    played_postgres(rows, 25).await
}

/// `endless_postgres` with its one column, `n`, of the type numbered `column_type` (25 text, 16 boolean, whose rows are
/// `t` and `f` by turns).
async fn played_postgres(rows: usize, column_type: i32) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = asked.clone();
    tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else { return };
        let message = |kind: u8, body: &[u8]| [&[kind][..], &(body.len() as i32 + 4).to_be_bytes(), body].concat();
        let mut description = 1i16.to_be_bytes().to_vec();
        description.extend_from_slice(b"n\0");
        description.extend_from_slice(&[0i32.to_be_bytes().as_slice(), &0i16.to_be_bytes(), &column_type.to_be_bytes(), &(-1i16).to_be_bytes(), &(-1i32).to_be_bytes(), &0i16.to_be_bytes()].concat());
        let table = |mut out: Vec<u8>| {
            for n in 0..rows {
                let value = if column_type == 16 { String::from(if n % 2 == 0 { "t" } else { "f" }) } else { n.to_string() };
                out.extend(message(b'D', &[1i16.to_be_bytes().as_slice(), &(value.len() as i32).to_be_bytes(), value.as_bytes()].concat()));
            }
            out
        };
        // The startup message, then signed in and ready
        let mut len = [0u8; 4];
        socket.read_exact(&mut len).await.unwrap();
        let mut startup = vec![0u8; i32::from_be_bytes(len) as usize - 4];
        socket.read_exact(&mut startup).await.unwrap();
        socket.write_all(&[message(b'R', &0i32.to_be_bytes()), message(b'Z', b"I")].concat()).await.unwrap();
        // What the extended protocol's messages since its last Sync asked for
        let mut parsed = false;
        let mut executed = false;
        let mut read_only = false;
        loop {
            let mut kind = [0u8; 1];
            if socket.read_exact(&mut kind).await.is_err() || socket.read_exact(&mut len).await.is_err() {
                return;
            }
            let mut body = vec![0u8; i32::from_be_bytes(len) as usize - 4];
            if socket.read_exact(&mut body).await.is_err() {
                return;
            }
            let text = |body: &[u8]| String::from_utf8_lossy(body).split('\0').find(|s| !s.is_empty()).unwrap_or_default().to_string();
            let out = match kind[0] {
                b'Q' => {
                    let sql = text(&body);
                    heard.lock().unwrap().push(sql.clone());
                    if ["SAVEPOINT", "RELEASE", "ROLLBACK TO"].iter().any(|w| sql.starts_with(w)) {
                        let word = sql.split_whitespace().next().unwrap_or_default();
                        [message(b'C', format!("{word}\0").as_bytes()), message(b'Z', b"T")].concat()
                    } else if ["BEGIN", "ROLLBACK", "COMMIT"].iter().any(|w| sql.starts_with(w)) {
                        read_only = sql == "BEGIN READ ONLY";
                        let word = sql.split_whitespace().next().unwrap_or_default();
                        [message(b'C', format!("{word}\0").as_bytes()), message(b'Z', b"T")].concat()
                    } else if rows == 0 && read_only && sql.contains("DeletePost") {
                        let refusal = b"SERROR\0C25006\0Mcannot execute DELETE in a read-only transaction\0\0";
                        [message(b'E', refusal), message(b'Z', b"E")].concat()
                    } else if rows == 0 {
                        [message(b'C', b"CALL\0"), message(b'Z', b"I")].concat()
                    } else {
                        table(message(b'T', &description))
                    }
                }
                b'P' => {
                    // (Its name first, then its text)
                    let sql = String::from_utf8_lossy(&body).split('\0').nth(1).unwrap_or_default().to_string();
                    heard.lock().unwrap().push(sql);
                    parsed = true;
                    continue;
                }
                b'E' => {
                    executed = true;
                    continue;
                }
                b'S' if parsed => {
                    parsed = false;
                    [message(b'1', b""), message(b't', &[1i16.to_be_bytes().as_slice(), &25i32.to_be_bytes()].concat()), message(b'T', &description), message(b'Z', b"T")].concat()
                }
                b'S' if executed => table(message(b'2', b"")),
                // (A statement closed)
                b'S' => [message(b'3', b""), message(b'Z', b"T")].concat(),
                b'X' => return,
                _ => continue,
            };
            let endless = rows > 0 && out.first() != Some(&b'C') && !parsed && (kind[0] == b'Q' || executed);
            socket.write_all(&out).await.unwrap();
            if endless {
                // (No end: it waits until the client leaves)
                let mut rest = Vec::new();
                let _ = socket.read_to_end(&mut rest).await;
                return;
            }
        }
    });
    (port, asked)
}

/// A PostgreSQL read keeps its rows as they come and stops once it has one more than it keeps, never waiting for the
/// rest of a table too large to hold (every row was read into memory first, to keep the first thousand), with
/// parameters or without.
#[tokio::test]
async fn a_postgres_read_stops_once_it_has_the_rows_it_keeps() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    crate::os::play(&app);
    for params in [Vec::new(), vec![String::from("x")]] {
        let (port, asked) = endless_postgres(5).await;
        let target = Target { kind: String::from("postgres"), host: String::from("127.0.0.1"), port, database: String::from("shop"), user: String::from("pat"), password: String::new(), file: PathBuf::new(), namespace: String::new(), tls: String::from("disable"), trust_cert: false, via: None };
        let sql = if params.is_empty() { "SELECT n FROM huge" } else { "SELECT n FROM huge WHERE a = $1" };
        let ask = Ask { sql: String::from(sql), params, read_only: true, rows: 3, timeout: Duration::from_secs(60) };
        let sets = tokio::time::timeout(Duration::from_secs(60), drivers::run(crate::os::of(&app), target, ask)).await.expect("it stops once it has its rows").unwrap();
        assert_eq!((sets[0].rows.clone(), sets[0].truncated), (vec![vec![json!("0")], vec![json!("1")], vec![json!("2")]], true), "{sql}");
        let asked = asked.lock().unwrap();
        assert!(asked[0] == "BEGIN READ ONLY" && asked.last().is_some_and(|last| last == sql), "{asked:?}");
    }
}

/// A PostgreSQL boolean shows as true or false, not the `t` and `f` a query run as text sends: each statement's columns
/// are described first, and only a boolean column's values are read as booleans (2026-12-19).
#[tokio::test]
async fn a_postgres_boolean_shows_as_true_or_false() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    crate::os::play(&app);
    for (column_type, want) in [(16, [json!(true), json!(false)]), (25, [json!("0"), json!("1")])] {
        let (port, _) = played_postgres(2, column_type).await;
        let target = Target { kind: String::from("postgres"), host: String::from("127.0.0.1"), port, database: String::from("shop"), user: String::from("pat"), password: String::new(), file: PathBuf::new(), namespace: String::new(), tls: String::from("disable"), trust_cert: false, via: None };
        let ask = Ask { sql: String::from("SELECT n FROM t"), params: Vec::new(), read_only: true, rows: 1, timeout: Duration::from_secs(60) };
        let sets = tokio::time::timeout(Duration::from_secs(60), drivers::run(crate::os::of(&app), target, ask)).await.unwrap().unwrap();
        assert_eq!(sets[0].rows, vec![vec![want[0].clone()]], "column type {column_type}");
    }
    assert_eq!(row_statements("select 1; insert into t values (';'); delete from t returning id; -- select\n with a as (select 2) select * from a"), ["select 1", "delete from t returning id", "-- select\n with a as (select 2) select * from a"]);
    assert!(row_statements("update t set a = 'select'; do $$ begin perform 1; end $$").is_empty());
}

/// A PostgreSQL change that's only a procedure called runs outside a transaction, as a procedure that commits can't
/// inside one; any other change runs in one, committed (2026-12-19: `call public.UpdatePendingDomains()` was refused
/// with "invalid transaction termination").
#[tokio::test]
async fn a_postgres_procedure_called_runs_outside_a_transaction() {
    assert!(lone_call("call public.UpdatePendingDomains();") && lone_call("-- now\nCALL x(1, 'a;b')"));
    assert!(!lone_call("call x(); delete from t") && !lone_call("select 'call x()'") && !lone_call("delete from t"));
    assert!(changes_data_in("call public.UpdatePendingDomains();", "postgres"), "a call is a change, asked first");
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    crate::os::play(&app);
    for (sql, sent) in [("call public.UpdatePendingDomains();", vec!["call public.UpdatePendingDomains();"]), ("DELETE FROM t", vec!["BEGIN", "DELETE FROM t", "COMMIT"])] {
        let (port, asked) = endless_postgres(0).await;
        let target = Target { kind: String::from("postgres"), host: String::from("127.0.0.1"), port, database: String::from("shop"), user: String::from("pat"), password: String::new(), file: PathBuf::new(), namespace: String::new(), tls: String::from("disable"), trust_cert: false, via: None };
        let ask = Ask { sql: String::from(sql), params: Vec::new(), read_only: false, rows: 3, timeout: Duration::from_secs(60) };
        tokio::time::timeout(Duration::from_secs(60), drivers::run(crate::os::of(&app), target, ask)).await.unwrap().unwrap();
        assert_eq!(*asked.lock().unwrap(), sent);
    }
}

/// A read that tried to change data (a function that deletes, called from a SELECT) is told apart, so it can be run
/// again as a change (2026-12-19: `SELECT featurerequests.DeletePost(...)` couldn't be run at all).
#[tokio::test]
async fn a_read_that_tried_to_change_data_is_told_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    crate::os::play(&app);
    let (port, _) = endless_postgres(0).await;
    let target = Target { kind: String::from("postgres"), host: String::from("127.0.0.1"), port, database: String::from("shop"), user: String::from("pat"), password: String::new(), file: PathBuf::new(), namespace: String::new(), tls: String::from("disable"), trust_cert: false, via: None };
    let sql = "SELECT featurerequests.DeletePost(1)";
    assert!(!changes_data_in(sql, "postgres"));
    let ask = Ask { sql: String::from(sql), params: Vec::new(), read_only: true, rows: 3, timeout: Duration::from_secs(60) };
    let err = tokio::time::timeout(Duration::from_secs(60), drivers::run(crate::os::of(&app), target, ask)).await.unwrap().unwrap_err();
    assert!(tried_change(&err), "{err}");
    assert!(tried_change("Cannot execute statement in a READ ONLY transaction.") && tried_change("attempt to write a readonly database"));
    assert!(!tried_change("relation \"t\" does not exist"));
}

/// What a read's transaction can't hold back is a change, asked first: another connection or server reached
/// (`dblink_exec`, `OPENQUERY`, quoted or not), another session ended, the server's files written, a SurrealDB API
/// run, or a function named with escapes that can't be read.
#[test]
fn what_reaches_past_a_reads_transaction_is_a_change() {
    for (hidden, kind) in [
        ("SELECT dblink_exec('dbname=shop', 'DELETE FROM orders')", "postgres"),
        ("SELECT * FROM pg_logical_slot_get_changes('audit', NULL, NULL)", "postgres"),
        ("SELECT pg_stat_reset()", "postgres"),
        ("SELECT pg_wal_replay_pause()", "postgres"),
        ("SELECT \"dblink_exec\"('dbname=shop', 'DELETE FROM orders')", "postgres"),
        ("SELECT * FROM public.DBLINK('dbname=shop', 'DELETE FROM orders RETURNING 1') AS t(n int)", "postgres"),
        ("SELECT U&\"dblin\\006B_exec\"('dbname=shop', 'DELETE FROM orders')", "postgres"),
        ("SELECT pg_terminate_backend(42)", "postgres"),
        ("SELECT lo_export(16384, '/tmp/x')", "postgres"),
        ("SELECT * FROM OPENQUERY(linked, 'DELETE FROM orders')", "sqlserver"),
        ("SELECT * FROM api::invoke('/purge')", "surrealdb"),
    ] {
        assert!(changes_data_in(hidden, kind), "{kind}: {hidden}");
        assert!(changes_data(hidden), "{hidden}");
    }
    assert!(!changes_data_in("SELECT link, blinked FROM orders", "postgres"), "only those functions' own names");
}

/// A played PostgreSQL that takes encrypted connections with a certificate for `name` that ended at `ends` (a year),
/// made by itself; or, with no name, refuses the password. Its port, and its certificate.
fn refusing_postgres(certificate: Option<(&str, i32)>) -> (u16, Option<rustls::pki_types::CertificateDer<'static>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let made = certificate.map(|(name, ends)| {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec![name.to_string()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(ends, 3, 29);
        (params.self_signed(&key).unwrap().der().clone(), key.serialize_der())
    });
    let cert = made.as_ref().map(|m| m.0.clone());
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut asked = [0u8; 8];
        let Some((cert, key)) = made else {
            // (Its startup message, then the refusal)
            socket.read_exact(&mut asked[..4]).unwrap();
            let mut rest = vec![0u8; u32::from_be_bytes(asked[..4].try_into().unwrap()) as usize - 4];
            socket.read_exact(&mut rest).unwrap();
            let body = b"SFATAL\0C28P01\0Mpassword authentication failed for user \"pat\"\0\0";
            socket.write_all(&[b"E".as_slice(), &(body.len() as u32 + 4).to_be_bytes(), body].concat()).unwrap();
            return;
        };
        socket.read_exact(&mut asked).unwrap();
        socket.write_all(b"S").unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], rustls::pki_types::PrivateKeyDer::Pkcs8(key.into()))
            .unwrap();
        let mut tls = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        // (Ends when the client refuses)
        while tls.is_handshaking() && tls.complete_io(&mut socket).is_ok() {}
    });
    (port, cert)
}

/// A connection refused says why: what's wrong with the server's certificate and what to do about it, or the server's
/// own message. (2026-12-15: only "error performing TLS handshake", and "db error" for a wrong password.)
#[tokio::test]
async fn a_refused_connection_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    crate::os::play(&app);
    for (certificate, says) in [(Some(("localhost", 2090)), "isn't from an issuer this computer trusts"), (None, "password authentication failed for user \"pat\"")] {
        let (port, _) = refusing_postgres(certificate);
        let tls = if certificate.is_some() { "require" } else { "disable" };
        let target = Target { kind: String::from("postgres"), host: String::from("127.0.0.1"), port, database: String::from("shop"), user: String::from("pat"), password: String::from("x"), file: PathBuf::new(), namespace: String::new(), tls: String::from(tls), trust_cert: false, via: None };
        let ask = Ask { sql: String::from("SELECT 1"), params: Vec::new(), read_only: true, rows: 3, timeout: Duration::from_secs(60) };
        let refused = tokio::time::timeout(Duration::from_secs(60), drivers::run(crate::os::of(&app), target, ask)).await.expect("it answers").unwrap_err();
        assert!(refused.contains(says), "{refused}");
        assert_eq!(refused.contains("Trust the server's own certificate"), certificate.is_some(), "{refused}");
    }
}

/// An expired certificate says when it ended, and one for another name says whose it is, from rustls's own check.
#[test]
fn a_refused_certificate_says_when_it_ended_or_whose_it_is() {
    for (name, ends, host, says) in [("db.example.com", 2024, "db.example.com", "expired on 2024-03-29"), ("db.example.com", 2090, "192.0.2.7", "is for db.example.com, not 192.0.2.7")] {
        let (port, cert) = refusing_postgres(Some((name, ends)));
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.unwrap()).unwrap();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider())).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth();
        let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::io::Write::write_all(&mut socket, &[0u8; 8]).unwrap();
        std::io::Read::read_exact(&mut socket, &mut [0u8; 1]).unwrap();
        let mut tls = rustls::ClientConnection::new(Arc::new(config), host.to_string().try_into().unwrap()).unwrap();
        let err = loop {
            if let Err(err) = tls.complete_io(&mut socket) {
                break err;
            }
        };
        let said = drivers::why(&err, host);
        assert!(said.contains(says), "{said}");
    }
}

/// Only a database on this computer or a local address may be reached without encryption: everywhere else it's
/// required, whatever the project's file says.
#[test]
fn encryption_is_required_but_for_a_local_database() {
    let tls = |host: &str, chosen: &str| tls_for(&Place { host: String::from(host), tls: String::from(chosen), ..Place::default() });
    for host in ["db.example.com", "8.8.8.8", "2606:4700::1111", "localhost.example.com", "10.example.com", "dbserver"] {
        for chosen in ["", "prefer", "disable", "require"] {
            assert_eq!(tls(host, chosen), "require", "{host} {chosen}");
        }
    }
    for host in ["localhost", "LOCALHOST ", "db.localhost", "127.0.0.1", "[::1]", "10.0.0.5", "172.16.3.4", "192.168.1.20", "fd00::5"] {
        assert_eq!((tls(host, "").as_str(), tls(host, "disable").as_str(), tls(host, "require").as_str()), ("prefer", "disable", "require"), "{host}");
    }
}

/// A PostgreSQL server that has no encryption is never sent a password when it's required; a local one's **When
/// offered** connects without.
#[tokio::test]
async fn a_server_without_encryption_is_refused_where_its_required() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    crate::os::play(&app);
    for (kind, tls) in [("postgres", "require"), ("mysql", "require"), ("mysql", "prefer")] {
        // (It hears what's sent, and answers that it has no encryption, as each kind does)
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (heard, mut hears) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let server = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            while let Ok((mut socket, _)) = listener.accept().await {
                let heard = heard.clone();
                tokio::spawn(async move {
                    if kind == "mysql" {
                        // (Its greeting: protocol 10, no SSL among what it can do)
                        let mut greeting = vec![10];
                        greeting.extend(b"8.0.0\0");
                        greeting.extend([1, 0, 0, 0]);
                        greeting.extend(b"abcdefgh\0");
                        greeting.extend([0x01, 0x82, 33, 2, 0, 0x08, 0x00, 21]);
                        greeting.extend([0; 10]);
                        greeting.extend(b"ijklmnopqrst\0mysql_native_password\0");
                        let mut packet = vec![greeting.len() as u8, 0, 0, 0];
                        packet.extend(greeting);
                        let _ = socket.write_all(&packet).await;
                    }
                    let mut bytes = vec![0; 4096];
                    while let Ok(read) = socket.read(&mut bytes).await {
                        if read == 0 {
                            break;
                        }
                        let _ = heard.send(bytes[..read].to_vec());
                        let _ = socket.write_all(b"N").await;
                    }
                });
            }
        });
        let target = Target { kind: String::from(kind), host: String::from("127.0.0.1"), port, database: String::from("shop"), user: String::from("pat"), password: String::from("s3cret"), file: PathBuf::new(), namespace: String::new(), tls: String::from(tls), trust_cert: false, via: None };
        let ask = Ask { sql: String::from("SELECT 1"), params: Vec::new(), read_only: true, rows: 1, timeout: Duration::from_secs(60) };
        let running = tokio::spawn(drivers::run(crate::os::of(&app), target, ask));
        let user_sent = |sent: &[u8]| sent.windows(3).any(|part| part == b"pat");
        if tls == "require" {
            let err = tokio::time::timeout(Duration::from_secs(60), running).await.unwrap().unwrap().unwrap_err();
            assert!(err.contains("refused"), "{kind}: {err}");
            while let Ok(sent) = hears.try_recv() {
                assert!(!user_sent(&sent), "{kind} was sent the sign-in unencrypted");
            }
        } else {
            // (It signs in without: the played server says nothing more, so that's as far as it goes)
            loop {
                let sent = tokio::time::timeout(Duration::from_secs(60), hears.recv()).await.expect("it signs in").unwrap();
                if user_sent(&sent) {
                    break;
                }
            }
            running.abort();
        }
        server.abort();
    }
}

/// A local SurrealDB with **When offered** is asked with encryption when it answers so, else without; the query and
/// the password are sent only once that's known.
#[tokio::test]
async fn a_local_surrealdb_is_asked_with_the_encryption_it_offers() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let played = crate::os::play(&app);
    let reply = |body: Value| crate::os::HttpReply { status: 200, headers: Vec::new(), body: body.to_string().into_bytes() };
    let target = |host: &str| Target { kind: String::from("surrealdb"), host: String::from(host), port: 8000, database: String::from("main"), user: String::from("root"), password: String::from("s3cret"), file: PathBuf::new(), namespace: String::from("app"), tls: String::from("prefer"), trust_cert: true, via: None };
    let ask = Ask { sql: String::from("SELECT 1"), params: Vec::new(), read_only: true, rows: 1, timeout: Duration::from_secs(60) };
    let answer = json!([{ "status": "OK", "result": [{ "n": 1 }] }]);
    played.reply("http://localhost:8000/health", reply(json!({})));
    played.reply("http://localhost:8000/sql", reply(answer.clone()));
    played.reply("https://127.0.0.1:8000/health", reply(json!({})));
    played.reply("https://127.0.0.1:8000/sql", reply(answer));
    for host in ["localhost", "127.0.0.1"] {
        assert_eq!(drivers::run(crate::os::of(&app), target(host), ask.clone()).await.unwrap()[0].rows, vec![vec![json!(1)]], "{host}");
    }
    let sent = played.sent();
    assert_eq!(sent.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(), ["https://localhost:8000/health", "http://localhost:8000/health", "http://localhost:8000/sql", "https://127.0.0.1:8000/health", "https://127.0.0.1:8000/sql"]);
    assert!(sent.iter().all(|s| s.trust_cert) && sent.iter().filter(|s| s.url.ends_with("/health")).all(|s| s.headers.is_empty()));
}
