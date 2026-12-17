# Agent tools: what is left to check

0.3.3 was tested on 2026-12-17 against a Windows 11 machine (German UI, input language German, connection keyboard
German), only on the desktop and in the Run dialog.

## Results with 0.3.3

| Check                                          | Result                                                                           |
| ---------------------------------------------- | -------------------------------------------------------------------------------- |
| `type` 160 characters with umlauts, €, symbols | Passes in the Run dialog; copied back unchanged                                  |
| `clipboard_read` right after `ctrl+c`          | Passes                                                                           |
| `clipboard_write`, one call at a time          | Passes; every paste had the new text                                             |
| `clipboard_write` and `ctrl+v` sent together   | Failed: pastes got the previous text, because parallel calls overtook each other |
| `shift` and `ctrl` clicks                      | Pass                                                                             |
| `hold_key Left` for 1 s                        | Passes: the cursor moved 15 places (1 press, then repeats)                       |
| `ctrl+z` with matching layout                  | Passes                                                                           |
| `right_click` on the desktop                   | Failed every time, also after a left-click; `shift+F10` opened the menu          |

## Fixed after 0.3.3, not yet checked on Windows

- **Parallel calls:** `rdpilot-mcp` handled each call in its own task, and each first looked up the window with a
  round trip of its own, so a later call could reach rdpilot first. Calls now wait their turn in the order they arrive.
  `calls_sent_together_arrive_in_order` in `tests/mcp.rs` fails without the fix. Check: send `clipboard_write` and
  `ctrl+v` pairs for several texts in one message and compare the pasted text.
- **Right-click:** a click sent the button's down and up in one packet. It now holds the button for 50 ms
  (`CLICK_HOLD` in `src/agent.rs`). Check: right-click the empty desktop right after connecting; the menu must open.

Not checked: typing in a console, and a `ctrl+shift` click (Windows may switch the input language on `ctrl+shift`).

Fix what fails in a following release. When everything passes, delete this file.
