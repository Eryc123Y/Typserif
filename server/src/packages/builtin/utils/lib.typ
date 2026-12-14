/// Shows a drawing from the drive that owns this document or project.
///
/// - path (str): The drawing's folder path and title, such as `"Folder/My drawing"` or
///   `"/Folder/My drawing"`.
/// - ..args: Any other arguments of `image`, such as `width` or `alt`.
///
/// The server sends only the drawings this helper asks for: it places their keys in
/// `metadata` labelled `<typserif-drawing>`, and a drawing the server has not looked up
/// yet shows nothing until it has.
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
