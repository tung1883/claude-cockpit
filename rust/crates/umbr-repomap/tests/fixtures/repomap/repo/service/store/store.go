package store

type Store struct {
	Name string
}

func Open() *Store { return &Store{} }
