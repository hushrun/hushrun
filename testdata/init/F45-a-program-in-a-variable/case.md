# F45: a program in a variable of the job's env

**Pattern.** `${{ env.CARGO }} test --workspace`, where the job's `env` sets `CARGO: cargo`; and,
in a job that builds for other targets, the same, after a step that writes `CARGO=cross` and
`TARGET_FLAGS=--target ${{ matrix.target }}` to `$GITHUB_ENV`; and `cargo +nightly test --benches`
in a job of its own.

**Mirrors.** ripgrep's `ci.yml` at 91f5d22, whose workspace test init missed on 2026-11-30 while
it named the benches' line `test`.

**Expected after ADR 0170.** init wraps the first as `test`: the job's `env` names one program, and
no step changes it. The second it lists under "Could also wrap" as `cross-test`, saying that an
earlier step may set `CARGO` to `cross` and that it can't vouch for `TARGET_FLAGS`. The benches'
line is `benches-test`: a lesser line doesn't take the workspace test's name.
