def total(prices):
    return sum(prices)


def with_discount(price, percent):
    return price * (100 - percent) / 100


def cheapest(prices):
    return min(prices)


def in_stock(stock, name):
    return stock.get(name, 0) > 0
