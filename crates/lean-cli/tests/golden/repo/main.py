from other import remote, shared


class Job:
    def run(self, other):
        self.step()
        other.step()
        helper()
        remote()
        shared()

    def step(self):
        pass


def helper():
    remote()


remote()
