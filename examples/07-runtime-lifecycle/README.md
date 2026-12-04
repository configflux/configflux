# 07 — Runtime lifecycle

The full runtime write lifecycle, driven over the runtime command line the way
a technician or a service drives it in the field: open a session on a resolved
configuration, trim a parameter, watch the write go dirty, roll it back, trim
it again and commit it, be refused a batch that breaks the model, re-time the
auto-reset policy, leave a write uncommitted until it expires, and re-open the
committed configuration as a restarted device would.

Each `runtime` command runs as its own process against the binaries from the
release tarball, and nothing survives between two commands except what the
caller carries. Read this example first if you integrate a service or a robot
with the runtime.

## What it shows

- **The session is the snapshot you carry.** The runtime keeps no state
  between commands. Each response carries a `runtime_snapshot`, and the next
  request carries it back. A refused command returns no snapshot, so you keep
  the one you already have: nothing changed.
- **A write stays dirty until you decide.** `set-parameter` holds a value as an
  uncommitted (dirty) write. `list-dirty-parameters` shows it, `rollback-dirty`
  discards it, and `commit-configuration` keeps it and moves the committed
  configuration id.
- **A batch is all or nothing.** `set-parameters-atomically` with one write the
  model forbids is refused whole: exit status 2, the offending path named, and
  the allowed write in the same batch not applied either.
- **Forgotten writes reset themselves.** The auto-reset policy decides how long
  an uncommitted write lives. `get-auto-reset-policy` and
  `set-auto-reset-policy` read and re-time it, and each change advances its
  revision.
- **A reset is reported, never silent.** Nothing runs between two commands, so
  a write whose deadline passes stays in effect until the next command that
  applies resets, such as a write, a rollback or a commit, resets it.
  `list-dirty-parameters` shows the write as expired and still dirty, and the
  command that resets it lists the reset in its `applied_resets`.
- **A committed configuration can be restored exactly.** Keep the committed
  overlay, and re-opening the same resolved configuration with it yields a
  session whose `get-configuration-identity` is byte-identical to the one
  before.

## The model

The model is [example 03](../03-motor-controller/)'s motor controller, copied
unchanged so this example stands on its own. Two of its parameters carry the
lifecycle:

| Parameter | Lifecycle | Role here |
|-----------|-----------|-----------|
| `component.motion_controller.param.pid_gain_trim` | `runtime` | the gain trim the session writes, rolls back, and commits |
| `component.motor_drive.param.control_mode` | `construction` | fixed when the drive is built; a runtime write to it is refused, which is what makes the step 7 batch invalid |

The session opens scope `all` resolved for a brushed DC motor, the high power
rating, and an absolute encoder.

## Run it

You need `python3` and three binaries from the release tarball: `compiler`,
`cfx`, and `runtime`. Point the example at them and run it from this directory:

```bash
export CONFIGFLUX_COMPILER=/path/to/configflux-vX.Y.Z-x86_64-linux/compiler
export CONFIGFLUX_CFX=/path/to/configflux-vX.Y.Z-x86_64-linux/cfx
export CONFIGFLUX_RUNTIME=/path/to/configflux-vX.Y.Z-x86_64-linux/runtime
cd examples/07-runtime-lifecycle
```

```console
$ ./run.sh
== 1. compile + cfx resolve: the configuration the session opens ==
  -> scope all: encoder_type=absolute, motor_class=brushed_dc, power_rating=high
== 2. runtime-open: a session on the resolved configuration ==
  -> committed pid_gain_trim = 0.1
  -> nothing is dirty: working configuration id == committed configuration id
== 3. set-parameter: trim the gain ==
  -> accepted: pid_gain_trim = 0.42, dirty until committed or rolled back
== 4. list-dirty-parameters: what is written but not committed ==
  -> dirty: all/component.motion_controller.param.pid_gain_trim
== 5. rollback-dirty (mode all): discard the trim ==
  -> rolled back: all/component.motion_controller.param.pid_gain_trim
  -> pid_gain_trim = 0.1 again, and nothing is dirty
== 6. commit-configuration: trim again and keep it ==
  -> committed all/component.motion_controller.param.pid_gain_trim: 0.1 -> 0.42
  -> the committed configuration id changed; working == committed again
== 7. set-parameters-atomically: one allowed write, one forbidden ==
  -> refused with exit 2: E_RUNTIME_LIFECYCLE_IMMUTABLE on component.motor_drive.param.control_mode
  -> applied_count 0 and no snapshot returned; pid_gain_trim is still 0.42
== 8. get/set/get-auto-reset-policy: re-time the reset of forgotten writes ==
  -> before: enabled, default_timeout_ms 30000, policy_revision 0
  -> after: enabled, default_timeout_ms 60000, policy_revision 1
== 9. auto-reset: a write left uncommitted past its deadline ==
  -> set-auto-reset-policy: default_timeout_ms 1000, then set-parameter: pid_gain_trim = 0.5
  -> 1.1 s later, list-dirty-parameters: still dirty, and expired: all/component.motion_controller.param.pid_gain_trim
  -> rollback-dirty (mode all): applied_resets reports the timeout reset of all/component.motion_controller.param.pid_gain_trim
  -> rolled_back_paths is empty, and pid_gain_trim = 0.42 again
== 10. runtime-open again, with the committed overlay ==
  -> pid_gain_trim = 0.42 in the re-opened session
  -> get-configuration-identity is byte-identical to the committed session's
Done: all ten steps held against these binaries.
```

`run.sh` checks every claim before it prints it. A step whose claim does not
hold stops the script with the reason and a non-zero exit status. The output
above is exact: the same binaries print the same bytes.

## What each step proves

1. **compile + cfx resolve.** The model compiles and resolves to one
   configuration. The runtime always opens a resolved configuration, never the
   model itself.
2. **runtime-open.** The runtime accepts the resolved configuration together
   with its compiled solver model and opens a session. The first read returns
   the committed value, and a session with no writes has equal working and
   committed configuration ids.
3. **set-parameter.** A parameter with the `runtime` lifecycle is writable in
   the field, and the response echoes the value it accepted.
4. **list-dirty-parameters.** The write is tracked as uncommitted, under its
   scope-qualified path.
5. **rollback-dirty.** Discarding the uncommitted writes restores the committed
   value and leaves nothing dirty. The response's `outcome` is `rolled_back`,
   because this command reverted the write.
6. **commit-configuration.** Committing makes the write part of the committed
   configuration. The response reports the change with its before and after
   values, the committed configuration id changes, and the session is clean
   again.
7. **set-parameters-atomically.** A batch is judged as a whole. One write to a
   `construction` parameter refuses the entire batch with exit status 2 and
   names the path. Nothing is applied, the allowed write included, and no
   snapshot comes back, so the session carries on from step 6.
8. **get/set/get-auto-reset-policy.** The policy that resets forgotten
   uncommitted writes can be read and changed at runtime. A session starts
   with the shipped default, and the change shows on the next read with an
   advanced revision.
9. **auto-reset of an expired write.** Under a one-second policy, a write left
   uncommitted for 1.1 seconds is past its deadline. Nothing reset it in
   between, because the runtime runs only while a command does:
   `list-dirty-parameters` still lists the write as dirty and names it in
   `expired_paths`, and changes nothing. The next command that applies resets,
   here `rollback-dirty`, resets the write first and reports that in
   `applied_resets` with the cause `timeout`. Its own `rolled_back_paths` is
   empty and its `outcome` is `nothing_dirty`, since nothing was left for the
   rollback to discard.
10. **runtime-open with the committed overlay.** A device that keeps the
    committed overlay across a restart gets its committed session back.
    Re-opening the same resolved configuration with it restores the committed
    value, and `get-configuration-identity` returns the same bytes as the
    committed session in step 6.

## Do a step by hand

`run.sh` writes every request it sends and every response it receives to
`out/`, as `<step>_<command>.request.json` and `<step>_<command>.response.json`.
A request is the `runtime_snapshot` from the previous response plus the
command's own fields. Its `schema_version` is the protocol version the runtime
reports in `runtime --version`, and `run.sh` reads it from there. Here is the
refused batch from step 7:

```console
$ python3 -c 'import json; r = json.load(open("out/07_set_parameters_atomically.request.json")); print(sorted(r)); print(r["writes"])'
['actor', 'runtime_snapshot', 'schema_version', 'writes']
[{'path': 'component.motion_controller.param.pid_gain_trim', 'value': 0.5}, {'path': 'component.motor_drive.param.control_mode', 'value': 'foc'}]
```

Send it again yourself. A refusal exits with status 2 and still writes a
well-formed response: `status` is `error`, the diagnostics name the reason, and
there is no `runtime_snapshot` to carry forward.

```console
$ "$CONFIGFLUX_RUNTIME" set-parameters-atomically --request-file out/07_set_parameters_atomically.request.json --response-file out/refused_again.response.json  # exit 2
$ python3 -c 'import json; r = json.load(open("out/refused_again.response.json")); print(r["status"], r["applied_count"], r["rejected_paths"], "runtime_snapshot" in r)'
error 0 ['component.motor_drive.param.control_mode'] False
```

The `# exit 2` at the end of the command is a shell comment recording the exit
status to expect, so copying the line runs the same command. The runtime exits
`0` when a command succeeded, `2` when it refused the command and said why in
the response, and `1` when the request never reached a verdict, such as a
missing file or malformed JSON.

Step 7's request is safe to send at any time: it carries the committed session
from step 6, which holds no uncommitted write for the auto-reset policy to
expire.

## Files

| File | Purpose |
|------|---------|
| `cue/00_definitions.cue`, `cue/10_components.cue` | The model's authored CUE source, example 03's unchanged |
| `00_definitions.json`, `10_components.json` | The exported chunks the compiler reads |
| `run.sh` | Compiles and resolves the model, then drives and checks the ten steps |

## Next steps

- [`docs/runtime-cli-contract.md`](../../docs/runtime-cli-contract.md) lists
  every runtime command, the request and response envelopes, and the exit
  statuses.
- [`docs/runtime-v2-contract.md`](../../docs/runtime-v2-contract.md) specifies
  the dirty-state, rollback, commit, identity, and auto-reset commands.
- [`docs/service-integration-guide.md`](../../docs/service-integration-guide.md)
  shows where this lifecycle fits in a service.
- The [examples index](../README.md) lists every example.
