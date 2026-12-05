# umbr-repomap

A library that makes a map of a git repository, for persons who must see its structure. The Map, Docs, Rules and Processes screens of [umbr](https://github.com/tung1883/umbr) use this library.

| Module | Function |
|---|---|
| `repomap` | Finds modules, references, loops and types. Shows the changes in each checkout. |
| `archdocs` | Writes architecture pages with Mermaid diagrams. It updates the text between the markers. |
| `flows` | Reads processes that are Mermaid state diagrams or sequence diagrams, with links to the code. |
| `rules` | Keeps statements about behavior. Each statement has a link to the code and, optionally, to a test. |
| `models` | Does a check of the Quint models that a page names, with TLC. |

The library reads Rust with `syn`. In TypeScript and JavaScript files, it reads only the imports. It reads Python, Java, Go, C, C++ and Zig with tree-sitter.

```
cargo run --example map -- path/to/repository
```

## Limits

- The library makes the map from the source text. It does not do a type check or a build.
- It reads a maximum of 4000 files. Each file can have a maximum of 1.5 MB.
- It keeps files in `.umbr/` in the repository, and in the data folder that your program gives.
- `git` must be on the `PATH`. The models also need Node and Java.

## Commands from a repository

CAUTION: Do not trust a test command from a repository. The command can cause damage to your computer.

A rule can have a test command, and the command comes with the repository. `rules::run` runs the command only after `rules::approve` records that exact command on this computer. Show the command to a person first.

## Stability

Before version 1.0, a new minor version can change the API.

## License

MIT or Apache-2.0. You can select the license.
