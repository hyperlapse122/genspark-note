import { parseAdvertisement } from "@hyperlapse122/genspark-note-protocol";

const bytes = Buffer.from("3630320200000000014753504b485740d24600001841314e56", "hex");
console.log(parseAdvertisement(bytes, "SecondBrain Note"));
