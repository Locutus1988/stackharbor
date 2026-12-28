cask "stackharbor" do
  version "1.7.1"
  sha256 "dc87d73b0fc0429c993317de52dcd67aed79486682c54d072ba1cc756685743c"

  url "https://github.com/Locutus1988/stackharbor/releases/download/v#{version}/Stackharbor_#{version}_aarch64.dmg"
  name "Stackharbor"
  desc "Docker-Verwaltung in der macOS-Menüleiste"
  homepage "https://github.com/Locutus1988/stackharbor"

  depends_on arch: :arm64

  app "Stackharbor.app"


  zap trash: [
    "~/Library/Application Support/Stackharbor",
    "~/Library/Logs/Stackharbor",
  ]
end
