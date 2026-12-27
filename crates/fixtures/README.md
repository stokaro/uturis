# Test files

Add uturis-fixtures as a Git dev-dependency at the same revision as the reader.
Use uturis_fixtures::files() to find a file by name, or call
uturis_fixtures::pdf::four_page_pdf() directly. Each run builds the files in
memory from the same functions as the PDF and picture tests. No downloads.
The mail and RTF seeds are for consumers until the office reader arrives.

CI runs the changed tests with cargo test --workspace on each pull request.
It tries 16 changes per seed. The test log names the seed and round before the
call. Reproduce the bytes with changed(&file, round). Errors are normal. A panic
fails the test. This is a fixed mutation smoke test, not coverage-guided fuzzing.
See docs/decisions/pdf-comparison.md for external sets used by hand only.
