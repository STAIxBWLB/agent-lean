pub fn remote() {}

pub fn shared() {}

mod inner {
    pub fn shared() {
        super::remote();
    }
}
