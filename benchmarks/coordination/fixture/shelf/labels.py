"""How an item is shown on a shelf label."""


def label_name(name):
    """Return the item name as the label shows it."""
    return name


def label_price(price):
    """Return the price as the label shows it."""
    return "%.2f" % price


def label_stock(qty):
    """Return the stock count as the label shows it."""
    return str(qty)


def label_code(name):
    """Return the short code printed under the name."""
    return name.upper()
