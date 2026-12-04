# Importing UVL Feature Models

Status: guide

ConfigFlux imports feature models written in the Universal Variability
Language (UVL) at its Boolean language level. The import writes one model
chunk, which you compile like any other source.

## Running the import

```
configflux-compiler import-uvl --input model.uvl --out model.json
configflux-compiler compile --source model.json --out out/cmp
```

On success the command exits 0, prints nothing and writes the chunk.
Importing the same file again writes the same bytes.

## What the chunk contains

- Every feature becomes a facet with the values `off` and `on` and the
  default `off`. The facet's `doc` is the feature's name as written.
- Facet ids are the names in lower-case snake case: `Credit Card` becomes
  `credit_card`. A name that starts with a digit, or is `true` or `false`,
  gets the prefix `f_`. A name that maps to an id already taken gets a
  number: the second `a` becomes `a_2`.
- The package is the namespace in snake case, or the file name without its
  extension when the model has no namespace. The version is `0.0.0`.
- The root feature is always on, and a feature that is on needs its parent
  on.
- A `mandatory` child is on whenever its parent is. An `optional` child is
  free. An `alternative` group lets exactly one child of a parent that is
  on be on; an `or` group needs at least one.
- Constraints written with `!`, `&`, `|`, `=>`, `<=>` and parentheses
  become model constraints with the same meaning.
- Feature attributes are read and ignored. Comments may appear anywhere.
  `include` may name only the `Boolean` level and its parts.

## What is refused

A construct outside the Boolean level is refused. The command prints one
line on standard error, exits 1 and writes nothing:

```
model.uvl:3: unsupported UVL construct 'group cardinality'
```

The refused constructs are `imports`, an `include` of any other language
level, group cardinality, feature cardinality, typed features, and
arithmetic, comparison and aggregate expressions in constraints. Malformed
input, such as indentation that mixes tabs and spaces or a constraint that
names an undeclared feature, is refused in the same form with its own
name.

## Limits

| Limit | Largest accepted value |
|---|---|
| input size | 64 MiB |
| feature tree depth | 256 levels |
| identifier length | 255 bytes |
| expression depth | 64 levels of nesting |
| condition length | 1 048 576 bytes for one generated condition |

A model past a limit is refused with
`model.uvl:<line>: UVL limit exceeded: <limit>`, where `<limit>` is the
name in the first column.
