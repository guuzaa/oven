(phase, inMode, misses, after, [nonempty, finished, changed, show, dismiss]) => {
  if (phase === "round") {
    if (changed) misses = 0;
    else if (inMode && nonempty) misses = Math.min(255, misses + 1);
  }
  const due = inMode && nonempty && after > 0 && misses >= after;
  if (phase === "accepted" && due) misses = 0;
  return JSON.stringify([misses, due, show && changed && nonempty, dismiss && finished]);
};
