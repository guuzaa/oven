return function(text)
    assert(type(text) == "string", "expected text")
    return utf8.len(text)
end
