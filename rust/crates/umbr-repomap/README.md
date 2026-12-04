# umbr-repomap

Maps a git repository for people who need to see its shape. It is the library behind the Map, Docs, Rules and Processes screens of [umbr](https://github.com/tung1883/umbr).

| Module | What it gives |
|---|---|
| `repomap` | modules, what refers to what, loops, types, what each checkout changed |
| `archdocs` | architecture pages with Mermaid diagrams, kept up to date between markers |
| `flows` | processes written as Mermaid state or sequence diagrams, linked to code |
| `rules` | statements about behaviour, linked to code and optionally to a test |
| `models` | Quint models named by a page, checked with TLC |

Rust is read with `syn`. TypeScript and JavaScript are read for their imports. Python, Java, Go, C, C++ and Zig are read with tree-sitter.

```
cargo run --example map -- path/to/repository
```

## Limits

- The map is built from source text. It does not type-check or run a build.
- At most 4000 files, each up to 1.5 MB.
- Files are kept under `.umbr/` in the repository, and in the data folder the caller passes in.
- It needs `git` on the `PATH`. Models need Node and Java.

## Running commands from a repository

A rule can carry a test command. It comes with the repository, so treat it as untrusted: `rules::run` runs it only after `rules::approve` recorded that exact command on this computer. Show it to a person first.

## Stability

Before 1.0 a new minor version may change the API.

## License

MIT or Apache-2.0, at your choice.
