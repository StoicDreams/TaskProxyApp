use super::*;
use crate::datatypes::{CurrentProject, SharedAppData};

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

/// A project with a SQLite database and a connection to it, its environments `dev` and `prod` (protected).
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
    assert!(databases_save(&app, databases).unwrap_err().contains("outside the project"));
    assert!(!outside.join("databases.json").exists());
}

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
    let ask = Ask { sql: String::from("DELETE FROM t"), params: Vec::new(), read_only: true, rows: 10 };
    assert!(drivers::sqlite(&target, &ask, Duration::from_secs(60)).is_err());
    let count: i64 = rusqlite::Connection::open(&file).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 1);
    // Several statements give a result each
    let ask = Ask { sql: String::from("SELECT a FROM t; SELECT a + 1 AS b FROM t"), params: Vec::new(), read_only: true, rows: 10 };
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
