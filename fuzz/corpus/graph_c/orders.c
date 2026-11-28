#include "orders.h"
#include <stddef.h>

#define LIMIT 4
#define CLAMP(x, lo, hi) ((x) < (lo) ? (lo) : (x) > (hi) ? (hi) : (x))

struct order {
    int id;
    size_t count;
};

typedef int (*order_cb)(struct order *order, void *data);

enum status { OPEN, CLOSED = 2 };

static const char *const PREFIX = "o-";

static int count_items(struct cart *cart);

struct order *place(struct cart *cart, int quantity, ...)
{
    struct order *order = new_order(count_items(cart), CLAMP(quantity, 1, LIMIT));
    hooks->log("placed %d", order->id);
    return order;
}

int (*picker(void))(int)
{
    return 0;
}
