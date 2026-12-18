# Agent tools: live check on Windows

Tested on 2026-12-18 against a Windows 11 machine (German UI, input language German, connection keyboard German), only
on the desktop and in the Run dialog, which was never run.

## Results

| Check                                               | Version | Result                                                                      |
| --------------------------------------------------- | ------- | --------------------------------------------------------------------------- |
| `type` 160 characters with umlauts, €, symbols      | 0.3.3   | Passes; copied back unchanged                                               |
| `clipboard_read` right after `ctrl+c`               | 0.3.3   | Passes                                                                      |
| `hold_key Left` for 1 s                             | 0.3.3   | Passes: 1 press, a pause, then repeats (15 places)                          |
| `ctrl+z` with matching layout                       | 0.3.3   | Passes                                                                      |
| `right_click` on the desktop right after connecting | 0.3.4   | Passes; failed in 0.3.3, which sent button down and up in one packet        |
| `double_click` on a word                            | 0.3.4   | Passes: the word is selected                                                |
| `ctrl` and `shift` clicks on desktop icons          | 0.3.4   | Pass                                                                        |
| Tool calls sent together                            | 0.3.4   | Keep their order                                                            |
| `clipboard_write` right after a paste               | 0.3.4   | Fails: every other paste got the previous text                              |
| `clipboard_write` right after a paste               | 0.3.5   | Still failed with 0.5 s; passes with 1 s after the paste, fixed after 0.3.5 |

## Fixed after 0.3.5, not yet checked on Windows

After a paste, Windows needs a moment before it takes new text: text offered sooner is accepted but lost, and the next
paste gets the old text again. One call at a time, or with 1 s between a paste and the next `clipboard_write`, every
paste was right; 0.3.5 waited 0.5 s and still lost every other text. `clipboard_write` now waits until 1 s after the
last action and after the remote last fetched the text (`PASTE_SETTLE` in `src/clipboard.rs`).

Check: in one message, send `clipboard_write` and `ctrl+v` for five different texts into the Run dialog, then
`ctrl+a`, `ctrl+c` and `clipboard_read`. All five texts must appear in order.

Not checked: typing into a console, and a `ctrl+shift` click (Windows may switch the input language on `ctrl+shift`).
When the check passes, delete this file.
