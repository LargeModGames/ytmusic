# Fixtures

Each file is a real API answer that `scrub.mjs` cut to a few rows. The structure is real. All names, ids, tokens, pictures and addresses are invented.

To add a fixture, save a raw answer outside the repository and run:

```
node scrub.mjs <answer.json> <fixture.json> [rows per list]
```

Read the result before you commit it. A raw answer of a signed-in account holds private data, so never commit one. Signed-in shapes that are known only from documentation are written by hand and their name starts with `doc_`.
