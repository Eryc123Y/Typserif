#let drawing(path, ..args) = {
  let name = path.trim(".drawing", at: end, repeat: false)
  let key = (if name.starts-with("/") { name } else { "/" + name }) + ".drawing"
  [#metadata(key) <typserif-drawing>]
  if key in sys.inputs {
    image(sys.inputs.at(key), format: "svg", ..args)
  } else if key in str(sys.inputs.at("typserif/drawings", default: bytes(""))).split("\n") {
    panic("There is no drawing at " + repr(name) + ". Use its folder path and title, such as \"Folder/My drawing\".")
  }
}
