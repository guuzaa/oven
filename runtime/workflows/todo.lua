-- Return the new streak and whether to attach a reminder, show the list or clear it.
return function(event, in_mode, misses, after, nonempty, finished, changed, show, dismiss)
    if event == "round" then
        if changed then misses = 0
        elseif in_mode and nonempty then misses = math.min(255, misses + 1) end
    end
    local due = in_mode and nonempty and after > 0 and misses >= after
    if event == "accepted" and due then misses = 0 end
    return misses, due, show and changed and nonempty, dismiss and finished
end
