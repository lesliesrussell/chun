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
