mod common;
use common::{Sandbox, chun, ok};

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

#[test]
fn http_serves_requests_in_run_and_petite() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::process::{Child, Command, Stdio};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn request(port: u16, bytes: &[u8]) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream.write_all(bytes).unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        text
    }

    let sb = Sandbox::new("http");
    ok(&sb.chun("", &["init", "api"]));
    sb.write("api/test/http.test.ss", include_str!("stdlib/http.test.ss"));
    ok(&sb.chun("api", &["test", "http.test.ss"]));
    sb.write(
        "api/test/fetch.test.ss",
        include_str!("stdlib/fetch.test.ss"),
    );
    sb.write(
        "api/src/main.ss",
        r#"(import (chezscheme) (chun http))
(define (post request)
  (json-response
    (vector (cdr (assoc "id" (request-params request)))
            (cdr (assoc "q" (request-query request)))
            (request-header request "X-Test")
            (request-json request))))
(define (stream request)
  (let ([pieces (list (cdr (assoc "*" (request-params request))) "done")])
    (response (lambda ()
      (and (pair? pieces)
           (let ([next (car pieces)]) (set! pieces (cdr pieces)) next))))))
(define origin #f)
(define (proxy request)
  (response-then (fetch (string-append origin "/stream/same-loop"))
    (lambda (upstream) (response (response-text upstream)))))
(serve (router (route "POST" "/items/:id" post)
               (route "GET" "/stream/*" stream)
               (route "GET" "/proxy" proxy)
               (route "GET" "/redirect/first"
                 (lambda (request) (response "" 302 '(("Location" . "../stream/sub/path")))))
               (route "POST" "/preserve"
                 (lambda (request) (response "" 307 '(("Location" . "/items/saved?q=q"))))))
  '(host . "0.0.0.0") '(port . 0)
  (cons 'ready (lambda (port)
    (set! origin (string-append "http://127.0.0.1:" (number->string port)))
    (call-with-output-file "ready" (lambda (out) (display port out))))))
"#,
    );
    ok(&sb.chun("api", &["build", "--petite"]));
    for (exe, args) in [(chun(), &["run"][..]), ("./build/api", &[][..])] {
        let ready = sb.path("api/ready");
        let stderr = sb.path("api/server.stderr");
        let _ = std::fs::remove_file(&ready);
        let mut server = Server(
            Command::new(exe)
                .args(args)
                .current_dir(sb.path("api"))
                .stdout(Stdio::null())
                .stderr(std::fs::File::create(&stderr).unwrap())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let port = loop {
            if let Ok(text) = std::fs::read_to_string(&ready)
                && let Ok(port) = text.parse::<u16>()
            {
                break port;
            }
            assert_eq!(server.0.try_wait().unwrap(), None, "server exited");
            assert!(Instant::now() < deadline, "server did not report a port");
            sleep(Duration::from_millis(20));
        };
        assert_eq!(
            std::fs::read_to_string(&stderr).unwrap(),
            format!("Listening on http://127.0.0.1:{port}\n")
        );
        let text = request(port, b"POST /items/a%2fb?q=x+y HTTP/1.1\r\nHost: localhost\r\nx-test: yes\r\nContent-Length: 4\r\n\r\ntrue");
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.ends_with(r#"["a/b","x y","yes",true]"#), "{text}");
        let text = request(port, b"POST /items/a?q=b HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nnull\r\n0\r\n\r\n");
        assert!(text.ends_with(r#"["a","b",false,null]"#), "{text}");
        let text = request(
            port,
            b"GET /stream/sub/path HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert!(text.contains("Transfer-Encoding: chunked\r\n"), "{text}");
        assert!(
            text.ends_with("8\r\nsub/path\r\n4\r\ndone\r\n0\r\n\r\n"),
            "{text}"
        );
        let text = request(port, b"GET /proxy HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(text.ends_with("same-loopdone"), "{text}");
        let idle = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        ok(&sb.cmd_env(
            chun(),
            "api",
            &["test", "fetch.test.ss"],
            &[
                ("CHUN_TEST_HTTP_ORIGIN", &format!("http://localhost:{port}")),
                (
                    "CHUN_TEST_HTTP_IDLE",
                    &format!("http://{}", idle.local_addr().unwrap()),
                ),
            ],
        ));
        let text = request(port, b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(text.starts_with("HTTP/1.1 404"), "{text}");
        let text = request(port, b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nTransfer-Encoding: chunked\r\n\r\n");
        assert!(text.starts_with("HTTP/1.1 400"), "{text}");
    }
}

#[test]
fn websocket_upgrades_and_exchanges_frames() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    fn connect(port: u16) -> BufReader<TcpStream> {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut connection = BufReader::new(stream);
        connection.get_mut().write_all(
            b"GET /chat HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        ).unwrap();
        let mut headers = String::new();
        loop {
            let old = headers.len();
            assert_ne!(connection.read_line(&mut headers).unwrap(), 0);
            if &headers[old..] == "\r\n" {
                break;
            }
        }
        assert!(headers.starts_with("HTTP/1.1 101 "), "{headers}");
        assert!(headers.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
        connection
    }

    fn send(connection: &mut BufReader<TcpStream>, opcode: u8, message: &[u8]) {
        let mask = [5, 13, 37, 66];
        let mut frame = vec![opcode, u8::try_from(message.len()).unwrap() | 128];
        frame.extend(mask);
        frame.extend(message.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        connection.get_mut().write_all(&frame).unwrap();
    }

    fn receive(connection: &mut BufReader<TcpStream>, opcode: u8, message: &[u8]) {
        let mut header = [0; 2];
        connection.read_exact(&mut header).unwrap();
        assert_eq!(header, [opcode, u8::try_from(message.len()).unwrap()]);
        let mut payload = vec![0; message.len()];
        connection.read_exact(&mut payload).unwrap();
        assert_eq!(payload, message);
    }

    let sb = Sandbox::new("websocket");
    ok(&sb.chun("", &["init", "api"]));
    sb.write(
        "api/test/websocket.test.ss",
        include_str!("stdlib/websocket.test.ss"),
    );
    ok(&sb.chun("api", &["test", "websocket.test.ss"]));
    sb.write(
        "api/src/main.ss",
        r#"(import (chezscheme) (chun http) (chun websocket))
(define rooms (make-websocket-rooms))
(define (handler request)
  (websocket-upgrade request
    (cons 'rooms rooms)
    (cons 'open (lambda (ws)
      (websocket-subscribe! ws "room")
      (websocket-send! ws "ready")))
    (cons 'message (lambda (ws value)
      (cond
        [(equal? value "large")
         (websocket-send! ws (if (websocket-send! ws (make-bytevector 1048576)) "accepted" "full"))]
        [(equal? value "close") (websocket-close! ws 1000 "bye")]
        [else (websocket-publish! rooms "room" value)])))
    (cons 'close (lambda (ws code reason)
      (websocket-publish! rooms "room" reason)))))
(serve (router (route "GET" "/chat" handler))
  '(port . 0)
  (cons 'ready (lambda (port) (display port) (newline) (flush-output-port (current-output-port)))))
"#,
    );
    ok(&sb.chun("api", &["build", "--petite"]));
    let mut server = Command::new("./build/api")
        .current_dir(sb.path("api"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut port = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut port)
            .unwrap();
        let port = port.trim().parse().unwrap();
        let mut first = connect(port);
        let mut second = connect(port);
        receive(&mut first, 129, b"ready");
        receive(&mut second, 129, b"ready");
        send(&mut first, 1, b"hel");
        send(&mut first, 137, b"ping");
        receive(&mut first, 138, b"ping");
        send(&mut first, 128, b"lo");
        receive(&mut first, 129, b"hello");
        receive(&mut second, 129, b"hello");
        send(&mut second, 130, &[0, 255]);
        receive(&mut first, 130, &[0, 255]);
        receive(&mut second, 130, &[0, 255]);
        send(&mut first, 129, b"large");
        receive(&mut first, 129, b"full");
        send(&mut first, 136, &[3, 232]);
        receive(&mut first, 136, &[3, 232]);
        receive(&mut second, 129, b"");
        send(&mut second, 137, b"done");
        receive(&mut second, 138, b"done");
        let mut third = connect(port);
        receive(&mut third, 129, b"ready");
        send(&mut third, 129, b"close");
        receive(&mut third, 136, b"\x03\xe8bye");
        send(&mut third, 136, b"\x03\xe8peer");
        receive(&mut second, 129, b"peer");
        let mut closed = [0; 1];
        assert_eq!(third.read(&mut closed).unwrap(), 0);
    }));
    let _ = server.kill();
    let _ = server.wait();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn https_serves_and_fetches_with_verified_certificates() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let sb = Sandbox::new("tls");
    ok(&sb.chun("", &["init", "api"]));
    sb.write(
        "api/localhost.pem",
        include_str!("fixtures/tls/localhost.pem"),
    );
    sb.write(
        "api/localhost-key.pem",
        include_str!("fixtures/tls/localhost-key.pem"),
    );
    sb.write("api/test/tls.test.ss", include_str!("stdlib/tls.test.ss"));
    sb.write(
        "api/src/main.ss",
        r#"(import (chezscheme) (chun http) (chun tls))
(define origin #f)
(define trust (tls-client-context "localhost.pem"))
(define (stream request)
  (let ([pieces '("encrypted" " response")])
    (response (lambda ()
      (and (pair? pieces)
           (let ([next (car pieces)]) (set! pieces (cdr pieces)) next))))))
(define (proxy request)
  (response-then (fetch (string-append origin "/stream") (cons 'tls trust))
    (lambda (result) (response (response-text result)))))
(serve (router (route "GET" "/stream" stream) (route "GET" "/proxy" proxy))
  '(port . 0)
  (cons 'tls (tls-server-context "localhost.pem" "localhost-key.pem"))
  (cons 'ready (lambda (port)
    (set! origin (string-append "https://localhost:" (number->string port)))
    (display port) (newline) (flush-output-port (current-output-port)))))
"#,
    );
    ok(&sb.chun("api", &["build", "--petite"]));
    let stderr = sb.path("api/server.stderr");
    let mut server = Command::new("./build/api")
        .current_dir(sb.path("api"))
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&stderr).unwrap())
        .spawn()
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut port = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut port)
            .unwrap();
        port.trim().parse::<u16>().expect("HTTPS server port");
        assert_eq!(
            std::fs::read_to_string(&stderr).unwrap(),
            format!("Listening on https://127.0.0.1:{}\n", port.trim())
        );
        ok(&sb.cmd_env(
            chun(),
            "api",
            &["test", "tls.test.ss"],
            &[("CHUN_TEST_TLS_PORT", port.trim())],
        ));
    }));
    let _ = server.kill();
    let _ = server.wait();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}
