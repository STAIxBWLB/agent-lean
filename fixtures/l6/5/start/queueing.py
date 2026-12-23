from options import options


def batches(items, settings):
    config = options(settings)
    selected = items[:config["limit"]]
    size = config["workers"]
    return [selected[i:i + size] for i in range(0, len(selected), size)]
