# Secret handles live check (A26, Task B9)

Run in a throwaway instance (`./scripts/dev-run.sh`). Not yet run.

- [ ] `aivyx-pa secret set demo --tools shell.exec` (value `demo-value-123`).
- [ ] Ask "run `echo {{secret:demo}}` with the shell tool": the reply and
      Studio's tool card show `{{secret:demo}}`, never the value.
- [ ] `aivyx-pa audit export --event-type secret_used` shows the name only.
- [ ] Ask for `web.fetch https://example.com/?k={{secret:demo}}`: refused
      ("may not be sent to tool web.fetch").
- [ ] Studio Secrets page: list, add, bind, remove; no value ever shown.
- [ ] `aivyx-pa audit export --event-type secret_refused` and
      `secret_changed` show names, never values.
- [ ] A federation peer turn using a handle is refused with reason `peer`.
