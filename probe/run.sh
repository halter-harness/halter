set -eux
mkdir -p probe/w; cd probe/w
A=$(uname -m); [ $A = x86_64 ] && A=amd64
curl -sSLf -o gh.zip https://github.com/cli/cli/releases/download/v2.108.0/gh_2.108.0_macOS_$A.zip; unzip -oq gh.zip; cp gh_*/bin/gh .
curl -sSLf -o kubectl https://dl.k8s.io/release/v1.38.0/bin/darwin/$A/kubectl; chmod +x kubectl
curl -sSLf -o tf.zip https://releases.hashicorp.com/terraform/1.17.3/terraform_1.17.3_darwin_$A.zip; unzip -oq tf.zip
uv venv -q v; uv pip install -q --python v/bin/python cryptography openai
cd ../..; sw_vers; set +e; probe/w/v/bin/python probe/run.py
