;; chez-json-9dt.2
;; (json-strict): the whole library. Import this one.
;;   (import (json-strict))
;; The parts are also libraries of their own, for programs that want less:
;;   (json-strict core)    conditions, null, options
;;   (json-strict writer)  serializer and streaming writer
;;   (json-strict reader)  parser, event reader, NDJSON reader
;;   (json-strict access)  json-ref, json-set, json-update, conversions
(library (json-strict)
  (export
    json-null json-null?
    &json-error json-error? json-error-type
    &json-parse-error json-parse-error?
    json-error-line json-error-column json-error-offset
    &json-serialize-error json-serialize-error?
    json-error-report
    ;; chez-json-9dt.3
    json->string json-write json->bytevector ndjson-write
    make-json-writer json-writer?
    json-writer-start-object json-writer-end-object
    json-writer-start-array json-writer-end-array
    json-writer-key json-writer-value json-writer-finish
    ;; chez-json-9dt.4
    json-read-string json-read-port json-read-bytevector json-read-file
    make-json-reader json-reader? json-reader-next json-reader-value
    json-reader-read-value json-reader-depth
    json-reader-line json-reader-column json-reader-offset
    ;; chez-json-9dt.6
    make-ndjson-reader ndjson-read
    ;; chez-json-9dt.7
    json-ref json-set json-update json-alists->hashtables json-hashtables->alists)
  (import (json-strict core) (json-strict writer) (json-strict reader) (json-strict access)))
