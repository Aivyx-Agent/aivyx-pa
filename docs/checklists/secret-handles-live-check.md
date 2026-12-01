# Secret handles live check (A26, Task B9)

Run in a throwaway instance (dev-run environment: isolated HOME/XDG dirs,
llama-server 9B, `aivyx-pa daemon run`, turns over `--headless`).
Run 2026-12-01 on `feat/secret-handles`; Studio and peer items still open.

- [x] `aivyx-pa secret set demo --tools shell.exec` (value on stdin);
      `secret list` shows the name and binding only.
- [x] A shell turn with `{{secret:demo}}`: the reply and the tool call show
      the handle, never the value. A second turn writing it to a file
      (`echo {{secret:demo}} > proof.txt`) proved the shell received the real
      value while the model only saw the handle.
- [x] `aivyx-pa audit export` shows `SecretUsed` (turn, tool, `["demo"]`).
- [x] `web.fetch https://example.com/?k={{secret:demo}}`: refused, "secret
      demo may not be sent to tool web.fetch (secrets for web.fetch: none)";
      audit `SecretRefused` reason `tool`.
- [ ] Studio Secrets page: list, add, bind, remove; no value ever shown.
- [x] `SecretChanged` for set, bind and remove; names only. Neither test
      value appears in the audit export, the daemon log or any file under
      the instance's home (only in the sandbox file written on purpose).
- [ ] A federation peer turn using a handle is refused with reason `peer`
      (covered by unit tests; needs two instances).
