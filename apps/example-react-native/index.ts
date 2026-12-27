import { registerRootComponent } from "expo";
import deviceNote from "@hyperlapse122/genspark-note";

function App() {
  return null;
}

registerRootComponent(App);
deviceNote.getState().then(console.log, console.error);
