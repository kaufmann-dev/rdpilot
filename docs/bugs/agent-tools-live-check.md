# Agent tools: what is left to check before 0.3.2

The MCP tools were tested on 2026-12-17 against a Windows 11 machine (German UI, input language English (US)). The
problems found are fixed in code, but without a connection: `cargo test` covers the fixes against IronRDP's server, which
never turns down clipboard text and has no autocompletion. They need one check on Windows before the release.

## Results

| Tool                                                                        | Result on Windows                                                                    | Now                                                   |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ----------------------------------------------------- |
| `screenshot`, `zoom`, `status`, `wait`, `cursor_position`, `mouse_move`     | Work                                                                                 |                                                       |
| `left_click`, `double_click`, `triple_click`, `right_click`, `middle_click` | Work; with `ctrl+shift`, Shift arrived only after the click                          | Modifiers fixed, check on Windows                     |
| `left_click_drag`, `left_mouse_down`, `left_mouse_up`, `scroll`             | Work                                                                                 |                                                       |
| `key`                                                                       | Works                                                                                | Keys of a combination are now paced, check on Windows |
| `hold_key`                                                                  | Pressed the key once, without repeating it                                           | Fixed, check on Windows                               |
| `type`                                                                      | Text longer than about 30 characters came out garbled in consoles and the Run dialog | Fixed, check on Windows                               |
| `clipboard_write`                                                           | Windows sometimes turned the text down; the tool still answered OK                   | Fixed, check on Windows                               |
| `clipboard_read`                                                            | Right after `ctrl+c` it returned the previous text                                   | Fixed, check on Windows                               |

`run_powershell` never returned a result and is removed. It started a hidden PowerShell from the Run dialog that ran the
clipboard, which is how "ClickFix" malware works, so security software probably stopped it.

## Check on Windows

Run `cargo run --release`, connect, and register `target/release/rdpilot-mcp` in the agent (build it with
`cargo build --release`). Use only harmless windows such as Notepad or a console you opened. Compare text by copying it
back (`ctrl+a`, `ctrl+c`, `clipboard_read`), not from screenshots.

1. **`type`**: type a line of about 150 characters with symbols and umlauts into Notepad, a console in Windows Terminal,
   and the Run dialog while its history has an entry that starts the same way. Copy each back and compare. If it is
   still garbled, raise `KEYSTROKE_GAP` in `src/agent.rs`.
2. **`clipboard_write`**: write about 20 different texts in a row and paste each. Every call must either put the text
   there or return an error. rdpilot logs `Remote rejected our format list` whenever Windows turned one down.
3. **`clipboard_read`**: select text, `key ctrl+c`, then `clipboard_read` at once. It must return the new text.
4. **Modifiers**: select files with `shift` and `ctrl` clicks, then try a `ctrl+shift` click. Windows may switch the
   input language on `ctrl+shift`, which is its own shortcut for that and not a fault of rdpilot.
5. **`hold_key`**: hold `Down` for 2 seconds in a long text. The cursor must move one line, pause, then keep moving.
6. **Keyboard layout**: set the connection's **Keyboard** to the input language Windows uses and check `key ctrl+z` in
   Notepad. RDP does not tell the client which input language is active, so `status` only points out the dependency.
7. **`right_click` on the desktop**: the first right-click after connecting showed no menu; after a left-click it
   worked. The cause is unknown. Try it right after connecting.

## Release

When the checks pass, release 0.3.2 as described in `AGENTS.md` and delete this file.
