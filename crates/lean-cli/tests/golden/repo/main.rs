struct Job;

impl Job {
    fn run(&self, other: &Job) {
        self.step();
        other.step();
        helper();
        remote();
        shared();
    }

    fn step(&self) {}
}

fn helper() {
    remote();
}

static READY: std::sync::LazyLock<()> = std::sync::LazyLock::new(remote());
