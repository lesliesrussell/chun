mod common;
use common::{Sandbox, ok};

#[test]
fn json_ships_with_run_test_and_built_programs() {
    let sb = Sandbox::new("stdlib");
    ok(&sb.chun("", &["init", "api"]));
    sb.write("api/test/json.test.ss", include_str!("stdlib/json.test.ss"));
    ok(&sb.chun("api", &["test", "json.test.ss"]));
    sb.write(
        "api/src/main.ss",
        "(import (chezscheme) (chun json))\n(display (json-stringify (json-parse \"[true,null,42]\")))\n",
    );
    let expected = "[true,null,42]";
    assert_eq!(ok(&sb.chun("api", &["run"])), expected);
    for args in [&["build"][..], &["build", "--petite"][..]] {
        ok(&sb.chun("api", args));
        assert_eq!(ok(&sb.cmd("./build/api", "api", &[])), expected);
    }
}

#[test]
fn sqlite_ships_with_run_test_and_built_programs() {
    let sb = Sandbox::new("sqlite");
    ok(&sb.chun("", &["init", "api"]));
    sb.write(
        "api/test/sqlite.test.ss",
        include_str!("stdlib/sqlite.test.ss"),
    );
    ok(&sb.chun("api", &["test", "sqlite.test.ss"]));
    sb.write(
        "api/src/main.ss",
        "(import (chezscheme) (chun sqlite))\n\
         (let ([db (sqlite-open \"state.sqlite\")])\n\
           (sqlite-execute db \"create table if not exists counter (n integer)\")\n\
           (sqlite-execute db \"insert into counter values (?)\" 2)\n\
           (write (sqlite-execute db \"select sum(n) as total from counter\"))\n\
           (sqlite-close db))\n",
    );
    assert_eq!(ok(&sb.chun("api", &["run"])), "(((\"total\" . 2)))");
    for (args, expected) in [
        (&["build"][..], "(((\"total\" . 4)))"),
        (&["build", "--petite"][..], "(((\"total\" . 6)))"),
    ] {
        ok(&sb.chun("api", args));
        assert_eq!(ok(&sb.cmd("./build/api", "api", &[])), expected);
    }
}
