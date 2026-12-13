package main

type Job struct{}

func (j Job) run(other Job) {
	j.step()
	other.step()
	helper()
	remote()
	shared()
}

func (j Job) step() {}

func helper() {
	remote()
}

var ready = remote()
