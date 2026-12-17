return text => { if(typeof text !== "string") throw Error("expected text"); return [...text].length; };
