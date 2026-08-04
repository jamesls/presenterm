---
title: Interactive PTY snippets
author: presenterm
---

Interactive PTY snippets
===

This deck shows the PTY execution modes added for live terminal demos.

Run it with snippet execution enabled:

```bash
cargo run -- -x examples/pty.md
```

Useful keys:

* `<c-e>` starts executable snippets on the current slide.
* `<c-g>` toggles keyboard focus for an interactive PTY.
* `q` exits the presentation after focus has been released.

<!-- end_slide -->

PTY option map
===

PTY snippets use the `+pty` attribute.

| Attribute | Behavior |
| --- | --- |
| `+pty` | Run inside a pseudo terminal. Presenter keys still control slides. |
| `+pty:interactive` | Forward typed keys to the running PTY. |
| `+pty:standby` | Reserve the PTY output area before the process starts. |
| `+pty:80:24` | Request an initial PTY size. |
| `+pty:interactive:standby:80:24` | Combine flags and dimensions. |

Flags are colon-delimited and can appear before the numeric size pair.

<!-- end_slide -->

Plain PTY
===

Use plain `+pty` for programs that need terminal rendering but do not need live input.

```bash +pty
printf '\033[2J\033[H'
printf '\033[1;36mplain PTY output\033[0m\n\n'
for i in 1 2 3 4; do
  printf 'frame %s/4\r' "$i"
  sleep 0.25
done
printf '\n\nThis process is done, so keys still control presenterm.\n'
```

Press `<c-e>` to run it.

<!-- end_slide -->

Interactive shell
===

`+pty:interactive` turns a running PTY into a live demo surface.

```bash +pty:interactive
export PS1='presenterm$ '
exec bash --noprofile --norc -i
```

Try:

```text
echo hello from the slide
pwd
printf '\e[32mcolor works\e[0m\n'
```

Press `<c-g>` to give keyboard control back to presenterm, then press it again to return to the shell.

<!-- end_slide -->

Standby Placeholder
===

`standby` keeps the PTY area visible before execution, which avoids a layout jump.

```bash +pty:standby:interactive
export PS1='standby$ '
exec bash --noprofile --norc -i
```

Before pressing `<c-e>`, the reserved PTY area is already part of the slide.

After pressing `<c-e>`, typing goes to the shell until `<c-g>` releases focus. Press `<c-g>` again to refocus it.

<!-- end_slide -->

Sized PTY
===

Add `<columns>:<rows>` when a demo should start with a predictable terminal size.

```bash +pty:interactive:60:10
export PS1='60x10$ '
printf 'requested PTY size: 60 columns by 10 rows\n'
printf 'run: stty size\n'
exec bash --noprofile --norc -i
```

The rendered area may still expand to fit the slide, but the child process starts with the requested PTY size.

<!-- end_slide -->

Combined Flags
===

Flags can be combined with the size pair.

```bash +pty:standby:interactive:70:12
export PS1='combined$ '
printf 'standby + interactive + 70:12\n'
printf 'try arrow keys, tab completion, ctrl-c, and alt keys here\n'
exec bash --noprofile --norc -i
```

Equivalent accepted order:

~~~markdown
```bash +pty:interactive:standby:70:12
```
~~~

<!-- end_slide -->

Focus Rule
===

Interactive focus is automatic only when exactly one visible interactive PTY is running.

```bash +pty:interactive:40:6
export PS1='one$ '
exec bash --noprofile --norc -i
```

```bash +pty:interactive:40:6
export PS1='two$ '
exec bash --noprofile --norc -i
```

If both PTYs are running, presenterm keeps keyboard focus so navigation remains unambiguous.

<!-- end_slide -->

Manual Test Checklist
===

1. Start this deck with `cargo run -- -x examples/pty.md`.
2. On each PTY slide, press `<c-e>` and confirm the process appears.
3. In interactive PTY slides, type commands and confirm they reach the shell.
4. Confirm arrows, tab, enter, backspace, `<c-c>`, and colored output work.
5. Press `<c-g>` and confirm slide navigation works, then press `<c-g>` again and confirm typing reaches the PTY.
6. Confirm `standby` slides reserve space before execution.
7. Confirm sized PTYs report the expected size with `stty size`.

<!-- end_slide -->

The end
===
