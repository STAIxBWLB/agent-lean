package main

type Other struct{}

func remote() int { return 1 }

func shared() {
	remote()
}

func (o Other) shared() {}
