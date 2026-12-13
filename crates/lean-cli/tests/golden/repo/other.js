exports.remote = function () {};

exports.shared = () => {
  exports.remote();
};

class Other {
  shared() {}
}
