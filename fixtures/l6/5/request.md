Extend parse_limit(text) to accept zero. Return an integer for a valid
limit from 0 through 10 inclusive. Keep raising ValueError for malformed
input and values outside the range.
A zero limit selects no items. Worker counts still range from 1 through 10.
