import { remote, shared } from "./other";

export class Job {
  run(other: Job): void {
    this.step();
    other.step();
    helper();
    remote();
    shared();
  }

  step(): void {}
}

function helper(): void {
  remote();
}

remote();
