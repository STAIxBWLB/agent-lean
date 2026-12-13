const { remote, shared } = require("./other");

class Job {
  run(other) {
    this.step();
    other.step();
    helper();
    remote();
    shared();
  }

  step() {}
}

function helper() {
  remote();
}

remote();
