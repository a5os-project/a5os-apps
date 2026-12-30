# A5OS Calculator

Launch `a5os-calculator` or open **Calculator** from the desktop. Type
`(125+75)*1.25` to see **250**. Press **Enter**, then type `-15%` to apply
a discount to that result. The answer is **212.5**.

The window follows the system appearance through [A5OS UI](https://github.com/a5os-project/a5os-ui).
The [launcher](data/org.a5os.Calculator.desktop) and
[icon](../data/org.a5os.Calculator.svg) use `org.a5os.Calculator`. Launching
again brings the existing window forward. Closing the window exits the app.

## Everyday use

| Action | Keys |
| --- | --- |
| Calculate and add to history | Enter or = |
| Continue with the answer | Type an operator after Enter |
| Start another calculation | Type a number or opening parenthesis after Enter |
| Correct an expression | Arrows, Backspace, Delete or select and replace |
| Clear the expression | Esc or AC |
| Copy the result | Ctrl+C with no selection, or the copy button |
| Copy part of the expression | Select text, then Ctrl+C |
| Paste | Ctrl+V |
| Open history | Ctrl+H or the clock button |
| Close Calculator | Ctrl+W or Ctrl+Q |

History keeps the last eight completed calculations in memory. Choose a row
to restore the calculation and continue with its answer. The adjacent copy
button leaves the current expression alone. Use **Clear History** to remove
the rows. Calculator writes no history file. Copied results go to the
desktop clipboard and can outlive the window.

## Arithmetic

Use a decimal point, unary signs, parentheses, `+`, `-`, `*`, `/` and postfix
`%`. The keypad and pasted expressions also accept `−`, `×` and `÷`.
Multiplication and division come before addition and subtraction. A
standalone percentage added to or subtracted from a subtotal uses that
subtotal as its base. For example, `240-15%` gives **204** and `240*15%`
gives **36**. In a product or quotient, `15%` means **0.15**.

The [parser](src/math.rs) accepts at most 256 characters and 24 levels of
parentheses. It constructs exact fractions using `num-bigint` and
`num-rational`. Both `0.1+0.2` and `1/3*3` compute exactly. A leading **≈**
marks a rounded decimal. Copying gives the displayed digits. Continuing
with an operator retains the exact fraction by grouping the original
expression. Scroll horizontally to inspect long answers. Results longer
than 256 characters and division by zero show an error. The input stays
editable.

## Verification

Run from the A5OS root with the workspace toolchain and GTK development
libraries. The UI check uses Xvfb, xauth, dbus-run-session, xdotool,
ImageMagick and the system Python with PyGObject and GTK 4.

```sh
cargo test --manifest-path apps/Cargo.toml --locked -j2 -p a5os-calculator
cargo clippy --manifest-path apps/Cargo.toml --locked -j2 -p a5os-calculator --all-targets -- -D warnings
desktop-file-validate apps/calculator/data/org.a5os.Calculator.desktop
bash apps/calculator/tests/ui.sh
```

The [UI check](tests/ui.sh) creates temporary home and XDG directories,
a private D-Bus session and a separate X11 display for each appearance.
It checks actual clipboard values, keyboard and keypad input, error
correction, history and narrow pointer targets. Inspect the captures in
`dist/calculator/`. GTK on Xvfb can log a frame timing warning when the
first popover opens. Check Wayland and screen readers separately.
